//! Lays out and draws the glass. Everything is in logical pixels.
use crate::app::{Action, App, Focus, Panel};
use crate::canvas::{Canvas, Icon, Rect, Tone};
use crate::engine::{Ask, DownloadState};
use crate::field::Field;
use shizuku_core::display_host;
use shizuku_glass::Shape;

const TEXT: f32 = 14.0;
const SMALL: f32 = 12.0;
const ROW: f32 = 40.0;

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// Soft drifting colours behind a new tab; BGRA.
pub fn backdrop(w: u32, h: u32, private: bool) -> Vec<u8> {
    let blobs: [([f32; 2], f32, [f32; 3]); 4] = if private {
        [([0.2, 0.3], 0.5, [0.22, 0.16, 0.36]), ([0.8, 0.2], 0.5, [0.10, 0.20, 0.34]),
         ([0.6, 0.9], 0.6, [0.28, 0.12, 0.26]), ([0.1, 0.9], 0.4, [0.06, 0.14, 0.20])]
    } else {
        [([0.15, 0.25], 0.5, [0.45, 0.78, 0.86]), ([0.85, 0.15], 0.5, [0.98, 0.80, 0.62]),
         ([0.65, 0.85], 0.6, [0.60, 0.62, 0.93]), ([0.15, 0.95], 0.5, [0.72, 0.90, 0.74])]
    };
    let base = if private { [0.07, 0.07, 0.11] } else { [0.93, 0.95, 0.98] };
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let (u, v) = (x as f32 / w as f32, y as f32 / h as f32);
            let mut c: [f32; 3] = base;
            for (at, r, colour) in blobs {
                let d = ((u - at[0]).powi(2) + (v - at[1]).powi(2)) / (r * r);
                let k = (-d * 3.0).exp();
                for i in 0..3 {
                    c[i] = lerp(c[i], colour[i], k);
                }
            }
            out.extend([c[2], c[1], c[0], 1.0].map(|v| (v * 255.0) as u8));
        }
    }
    out
}

/// How far a long text is shifted left to keep the caret in view.
fn field_scroll(c: &mut Canvas, f: &Field, width: f32) -> f32 {
    let (text, caret) = f.shown();
    let x = c.measure(&text[..caret], TEXT);
    if f.focused { (x - width + 24.0).max(0.0) } else { 0.0 }
}

pub fn caret_at(c: &mut Canvas, f: &Field, area: Rect, x: f32) -> usize {
    let x = x - area.x + field_scroll(c, f, area.w);
    let ends = f.text.char_indices().map(|(i, _)| i).chain([f.text.len()]);
    let mut best = (f32::MAX, 0);
    for i in ends {
        let d = (c.measure(&f.text[..i], TEXT) - x).abs();
        if d < best.0 {
            best = (d, i);
        }
    }
    best.1
}

struct Row {
    icon: Option<Icon>,
    text: String,
    note: String,
    action: Action,
    end: Option<(Icon, Action)>,
    on: bool,
}

fn row(icon: Icon, text: &str, note: &str, action: Action) -> Row {
    Row { icon: Some(icon), text: text.into(), note: note.into(), action, end: None, on: false }
}

impl App {
    fn glass(&mut self, r: Rect, radius: f32, frost: f32, opacity: f32) {
        self.shapes.push(Shape { x: r.x, y: r.y, w: r.w, h: r.h, radius, frost, opacity });
    }

    fn hover(&self, r: Rect) -> bool {
        r.contains(self.mouse)
    }

    /// Swells a little while held down, like the glass gives way.
    fn swell(&self, r: Rect, action: &Action) -> Rect {
        let held = self.pressed.as_ref() == Some(action);
        if held { r.inset(-3.0 * self.press.value) } else { r }
    }

    fn icon_button(&mut self, c: &mut Canvas, r: Rect, icon: Icon, action: Action, enabled: bool, alpha: f32) {
        if enabled && alpha > 0.5 {
            if self.hover(r) {
                c.round_rect(r.inset(3.0), r.h, Tone::Highlight, alpha);
            }
            self.hits.push((r, action));
        }
        c.icon(icon, r.center(), 20.0, Tone::Ink, alpha * if enabled { 0.95 } else { 0.3 });
    }

    fn draw_field(&mut self, c: &mut Canvas, area: Rect, focus: Focus, hint: &str) {
        let f = match focus {
            Focus::Find => &self.find,
            Focus::Dialog => &self.input,
            _ => &self.address,
        };
        let (text, caret) = f.shown();
        let scroll = field_scroll(c, f, area.w);
        if f.focused {
            let sel = f.selection();
            if !sel.is_empty() && f.preedit.is_empty() {
                let a = (c.measure(&f.text[..sel.start], TEXT) - scroll).max(0.0);
                let b = (c.measure(&f.text[..sel.end], TEXT) - scroll).min(area.w);
                c.round_rect(Rect::new(area.x + a, area.center().1 - 11.0, b - a, 22.0), 4.0, Tone::Accent, 0.4);
            }
            let x = area.x + c.measure(&text[..caret], TEXT) - scroll;
            c.round_rect(Rect::new(x, area.center().1 - 9.0, 1.6, 18.0), 1.0, Tone::Accent, 1.0);
            if !f.preedit.is_empty() {
                let from = area.x + c.measure(&text[..f.cursor], TEXT) - scroll;
                c.round_rect(Rect::new(from, area.center().1 + 10.0, x - from, 1.5), 0.0, Tone::Ink, 0.8);
            }
        }
        if text.is_empty() {
            c.text(hint, area, TEXT, false, 0.55);
        } else {
            c.text_at(&text, area, scroll, TEXT, false, 1.0);
        }
        self.fields.push((area, focus));
    }

    pub fn caret_area(&mut self, c: &mut Canvas) -> Option<Rect> {
        let focus = self.focus;
        let area = self.fields.iter().find(|f| f.1 == focus)?.0;
        let f = self.field()?;
        let x = c.measure(&f.text[..f.cursor], TEXT) - field_scroll(c, f, area.w);
        Some(Rect::new(area.x + x, area.y, 2.0, area.h))
    }

    pub fn build(&mut self, c: &mut Canvas, w: f32, h: f32) {
        let k = self.compact.value;
        if self.tab().url.is_empty() && self.tab().error.is_none() {
            self.home(c, w, h);
        }
        self.tab_strip(c, w, k);
        let menu = self.bottom_bar(c, w, h, k);
        if self.find_open {
            self.find_bar(c, w);
        }
        if let Some(error) = self.tab().error.clone() {
            self.error_card(c, w, h, &error);
        }
        if self.focus == Focus::Address {
            self.suggestion_list(c, w, h);
        }
        if self.open.value > 0.01 {
            self.panel(c, w, h, menu);
        }
        self.dialog(c, w, h);
    }

    fn tab_strip(&mut self, c: &mut Canvas, w: f32, k: f32) {
        let y = lerp(10.0, -64.0, k);
        let n = self.tabs.len() as f32;
        let width = (n * 210.0).min(w - 90.0).max(120.0);
        let strip = Rect::new((w - width - 54.0) / 2.0, y, width, 40.0);
        let plus = Rect::new(strip.x + width + 12.0, y, 40.0, 40.0);
        let frost = self.tokens.frost_bar;
        self.glass(strip, 20.0, frost, 1.0);
        let swollen = self.swell(plus, &Action::NewTab);
        self.glass(swollen, 24.0, frost, 1.0);
        if k > 0.9 {
            return;
        }
        self.hits.push((strip, Action::Absorb));
        self.icon_button(c, plus, Icon::Plus, Action::NewTab, true, 1.0 - k);

        let each = width / n;
        for i in 0..self.tabs.len() {
            let r = Rect::new(strip.x + each * i as f32, y, each, 40.0);
            let active = i == self.active;
            let hover = self.hover(r);
            if active {
                c.round_rect(r.inset(4.0), 16.0, Tone::Highlight, 1.0);
            } else if hover {
                c.round_rect(r.inset(4.0), 16.0, Tone::Highlight, 0.5);
            }
            self.hits.push((r, Action::Select(i)));
            let (private, loading, progress) = (self.tabs[i].private, self.tabs[i].loading, self.tabs[i].progress);
            let mut left = r.x + 16.0;
            if private && each > 60.0 {
                c.icon(Icon::Private, (left + 7.0, r.center().1), 16.0, Tone::Ink, 0.9);
                left += 22.0;
            }
            let close = Rect::new(r.x + r.w - 34.0, y + 6.0, 28.0, 28.0);
            let closable = each > 74.0 && (active || hover);
            let right = if closable { close.x } else { r.x + r.w - 14.0 };
            let label = self.tabs[i].label().to_owned();
            c.text(&label, Rect::new(left, y, right - left, 40.0), 13.0, active, if active { 1.0 } else { 0.75 });
            if closable {
                self.icon_button_small(c, close, Action::Close(i));
            }
            if loading {
                let bar = Rect::new(r.x + 18.0, y + 34.0, (r.w - 36.0) * progress.clamp(0.05, 1.0), 2.0);
                c.round_rect(bar, 1.0, Tone::Accent, 1.0);
            }
        }
    }

    fn icon_button_small(&mut self, c: &mut Canvas, r: Rect, action: Action) {
        if self.hover(r) {
            c.round_rect(r.inset(3.0), 12.0, Tone::Highlight, 1.0);
        }
        c.icon(Icon::Close, r.center(), 14.0, Tone::Ink, 0.8);
        self.hits.push((r, action));
    }

    /// Returns where the menu button is, so panels can grow out of it.
    fn bottom_bar(&mut self, c: &mut Canvas, w: f32, h: f32, k: f32) -> Rect {
        let t = &self.tokens;
        let (full, small, margin, frost) = (t.bar_height, t.compact_height, t.margin, t.frost_bar);
        let height = lerp(full, small, k);
        let wide = (w - 2.0 * margin - 2.0 * (full * 2.0 + 12.0)).min(560.0);
        let host = display_host(&self.tab().url).to_owned();
        let narrow = (c.measure(&host, 13.0) + 44.0).clamp(90.0, wide.max(90.0));
        let width = lerp(wide, narrow, k);
        let bar = Rect::new((w - width) / 2.0, h - margin - height, width, height);
        let side = full * 2.0;
        // The side buttons slide into the bar and melt into it as it shrinks.
        let left = Rect::new(lerp(bar.x - 12.0 - side, bar.x, k), bar.y, lerp(side, height, k), height);
        let right_x = lerp(bar.x + bar.w + 12.0, bar.x + bar.w - height, k);
        let right = Rect::new(right_x, bar.y, lerp(side, height, k), height);
        if k < 0.98 {
            // Shrinking on the way in keeps the merged outline a clean capsule.
            for side in [left, right] {
                self.glass(side.inset(k.clamp(0.0, 1.0) * 11.0), height / 2.0, frost, 1.0);
            }
        }
        let grown = self.swell(bar, &Action::EditAddress);
        self.glass(grown, grown.h / 2.0, frost, 1.0);

        let menu = Rect::new(right.x + full, right.y, full, height);
        if k > 0.5 {
            self.hits.push((bar, Action::Expand));
            c.text(&host, Rect::new(bar.x + 22.0, bar.y, bar.w - 40.0, bar.h), 13.0, true, (k - 0.5) * 2.0);
            return menu;
        }
        let fade = 1.0 - k * 2.0;
        self.hits.extend([(left, Action::Absorb), (right, Action::Absorb)]);
        let (back, forward) = (self.tab().back, self.tab().forward);
        self.icon_button(c, Rect::new(left.x, left.y, full, height), Icon::Back, Action::Back, back, fade);
        self.icon_button(c, Rect::new(left.x + full, left.y, full, height), Icon::Forward, Action::Forward, forward, fade);
        let url = self.tab().url.clone();
        let saved = self.store.is_bookmarked(&url);
        let star = if saved { Icon::StarFilled } else { Icon::Star };
        let can_save = url.starts_with("http") || url.starts_with("file");
        self.icon_button(c, Rect::new(right.x, right.y, full, height), star, Action::Bookmark, can_save, fade);
        let toggle = if self.panel.is_some() { Action::ClosePanel } else { Action::ShowPanel(Panel::Main) };
        self.icon_button(c, menu, Icon::More, toggle, true, fade);

        let reload = Rect::new(bar.x + bar.w - height, bar.y, height, height);
        if self.focus == Focus::Address {
            self.hits.push((bar, Action::Absorb));
            c.icon(Icon::Search, (bar.x + 24.0, bar.center().1), 17.0, Tone::Ink, 0.7 * fade);
            let area = Rect::new(bar.x + 42.0, bar.y, bar.w - 62.0, bar.h);
            self.draw_field(c, area, Focus::Address, "検索またはアドレスを入力");
            return menu;
        }
        self.hits.push((bar, Action::EditAddress));
        if url.is_empty() {
            let area = Rect::new(bar.x + 42.0, bar.y, bar.w - 62.0, bar.h);
            c.icon(Icon::Search, (bar.x + 24.0, bar.center().1), 17.0, Tone::Ink, 0.7 * fade);
            c.text("検索またはアドレスを入力", area, TEXT, false, 0.55 * fade);
            return menu;
        }
        let local = ["localhost", "127.0.0.1", "[::1]"].iter().any(|l| host.starts_with(l));
        let insecure = url.starts_with("http://") && !local;
        let label = if insecure { format!("安全ではありません · {host}") } else { host };
        let secure = url.starts_with("https://") && self.tab().error.is_none();
        let text = c.measure(&label, TEXT).min(bar.w - 2.0 * height - 20.0);
        let x = bar.x + (bar.w - text) / 2.0;
        if secure {
            c.icon(Icon::Lock, (x - 11.0, bar.center().1), 14.0, Tone::Ink, 0.7 * fade);
        }
        c.text(&label, Rect::new(x, bar.y, text + 2.0, bar.h), TEXT, false, fade);
        let icon = if self.tab().loading { Icon::Stop } else { Icon::Reload };
        self.icon_button(c, reload, icon, Action::Reload, true, fade);
        menu
    }

    fn find_bar(&mut self, c: &mut Canvas, w: f32) {
        let r = Rect::new(w - 390.0 - 14.0, 62.0, 390.0, 44.0);
        self.glass(r, 22.0, 0.7, 1.0);
        self.hits.push((r, Action::Absorb));
        c.icon(Icon::Search, (r.x + 22.0, r.center().1), 16.0, Tone::Ink, 0.7);
        self.draw_field(c, Rect::new(r.x + 40.0, r.y, 170.0, r.h), Focus::Find, "ページ内を検索");
        if !self.find.text.is_empty() {
            let count = match self.found {
                (n, 0) => format!("{n}件"),
                (n, at) => format!("{at} / {n}"),
            };
            c.text(&count, Rect::new(r.x + 214.0, r.y, 60.0, r.h), SMALL, false, 0.7);
        }
        for (i, (icon, action)) in [
            (Icon::Up, Action::FindPrevious), (Icon::Down, Action::FindNext), (Icon::Close, Action::FindClose),
        ].into_iter().enumerate() {
            self.icon_button(c, Rect::new(r.x + 276.0 + 36.0 * i as f32, r.y + 4.0, 36.0, 36.0), icon, action, true, 1.0);
        }
    }

    fn home(&mut self, c: &mut Canvas, w: f32, h: f32) {
        let private = self.tab().private;
        let marks: Vec<(String, String)> =
            self.store.bookmarks().iter().rev().take(8).map(|e| (e.title.clone(), e.url.clone())).collect();
        if private || marks.is_empty() {
            let r = Rect::new((w - 420.0) / 2.0, h * 0.38 - 50.0, 420.0, 100.0);
            self.glass(r, 26.0, 0.5, 1.0);
            let (title, note) = if private {
                ("プライベートタブ", "履歴とCookieは、最後のプライベートタブを閉じると消えます")
            } else {
                ("Shizuku", "ブックマークしたページがここに並びます")
            };
            let tw = c.measure(title, 20.0);
            c.text(title, Rect::new((w - tw) / 2.0, r.y + 14.0, tw + 20.0, 36.0), 20.0, true, 1.0);
            let nw = c.measure(note, 13.0).min(390.0);
            c.text(note, Rect::new((w - nw) / 2.0, r.y + 52.0, nw + 2.0, 26.0), 13.0, false, 0.75);
            return;
        }
        let columns = marks.len().min(4) as f32;
        let (tw, th, gap) = (((w - 80.0) / columns - 24.0).min(170.0), 96.0, 24.0);
        let left = (w - columns * tw - (columns - 1.0) * gap) / 2.0;
        for (i, (title, url)) in marks.into_iter().enumerate() {
            let (col, line) = ((i % 4) as f32, (i / 4) as f32);
            let r = Rect::new(left + col * (tw + gap), h * 0.28 + line * (th + gap), tw, th);
            let action = Action::Open(url.clone());
            let grown = self.swell(r, &action);
            self.glass(grown, 24.0, 0.4, 1.0);
            if self.hover(r) {
                c.round_rect(grown.inset(3.0), 21.0, Tone::Highlight, 0.8);
            }
            let host = display_host(&url);
            let initial: String = host.chars().next().unwrap_or('•').to_uppercase().collect();
            c.text(&initial, Rect::new(r.x + 16.0, r.y + 12.0, 40.0, 34.0), 24.0, true, 1.0);
            c.text(if title.is_empty() { host } else { &title }, Rect::new(r.x + 16.0, r.y + 46.0, tw - 28.0, 20.0), 13.0, true, 0.95);
            c.text(host, Rect::new(r.x + 16.0, r.y + 66.0, tw - 28.0, 18.0), 11.0, false, 0.65);
            self.hits.push((r, action));
        }
    }

    fn error_card(&mut self, c: &mut Canvas, w: f32, h: f32, error: &str) {
        let r = Rect::new((w - 420.0) / 2.0, h * 0.4 - 80.0, 420.0, 160.0);
        self.glass(r, 26.0, 0.6, 1.0);
        self.hits.push((r, Action::Absorb));
        c.text("このページを開けません", Rect::new(r.x + 26.0, r.y + 18.0, 370.0, 30.0), 17.0, true, 1.0);
        c.text(error, Rect::new(r.x + 26.0, r.y + 52.0, 370.0, 24.0), 13.0, false, 0.75);
        self.button(c, Rect::new(r.x + r.w - 146.0, r.y + 104.0, 120.0, 38.0), "再読み込み", Action::Reload, true);
    }

    fn button(&mut self, c: &mut Canvas, r: Rect, label: &str, action: Action, main: bool) {
        let g = self.swell(r, &action);
        c.round_rect(g, g.h / 2.0, if main { Tone::Accent } else { Tone::Highlight }, 1.0);
        if self.hover(r) {
            c.round_rect(g, g.h / 2.0, Tone::Highlight, 0.6);
        }
        let tw = c.measure(label, TEXT);
        c.on_accent = main;
        c.text(label, Rect::new(r.x + (r.w - tw) / 2.0, r.y, tw + 8.0, r.h), TEXT, true, 1.0);
        c.on_accent = false;
        self.hits.push((r, action));
    }

    fn suggestion_list(&mut self, c: &mut Canvas, w: f32, h: f32) {
        let items = self.suggestions();
        if items.is_empty() {
            return;
        }
        let width = (w - 2.0 * self.tokens.margin).min(560.0);
        let height = items.len() as f32 * ROW + 16.0;
        let y = h - self.tokens.margin - self.tokens.bar_height - 14.0 - height;
        let r = Rect::new((w - width) / 2.0, y, width, height);
        self.glass(r, 24.0, self.tokens.frost_panel, 1.0);
        self.hits.push((r, Action::Absorb));
        for (i, e) in items.into_iter().enumerate() {
            let mut item = row(Icon::Clock, &e.title, display_host(&e.url), Action::Open(e.url.clone()));
            if self.store.is_bookmarked(&e.url) {
                item.icon = Some(Icon::StarFilled);
            }
            if item.text.is_empty() {
                item.text = e.url.clone();
            }
            item.on = self.suggestion == Some(i);
            self.draw_row(c, Rect::new(r.x + 8.0, r.y + 8.0 + i as f32 * ROW, r.w - 16.0, ROW), item, 1.0);
        }
    }

    fn draw_row(&mut self, c: &mut Canvas, r: Rect, item: Row, alpha: f32) {
        if self.hover(r) || item.on {
            c.round_rect(r.inset(1.0), 16.0, Tone::Highlight, alpha);
        }
        let mut left = r.x + 14.0;
        if let Some(icon) = item.icon {
            c.icon(icon, (left + 8.0, r.center().1), 17.0, Tone::Ink, 0.85 * alpha);
            left += 30.0;
        }
        let mut right = r.x + r.w - 12.0;
        self.hits.push((r, item.action));
        if let Some((icon, action)) = item.end {
            right -= 26.0;
            let e = Rect::new(right, r.y + 6.0, 28.0, 28.0);
            if self.hover(e) {
                c.round_rect(e, 14.0, Tone::Highlight, alpha);
            }
            c.icon(icon, e.center(), 14.0, Tone::Ink, 0.8 * alpha);
            self.hits.push((e, action));
        }
        if !item.note.is_empty() {
            let nw = c.measure(&item.note, SMALL).min((right - left) * 0.45);
            c.text(&item.note, Rect::new(right - nw, r.y, nw + 1.0, r.h), SMALL, false, 0.6 * alpha);
            right -= nw + 12.0;
        }
        c.text(&item.text, Rect::new(left, r.y, right - left, r.h), TEXT, false, alpha);
    }

    fn panel_rows(&self, panel: Panel) -> (&'static str, Vec<Row>) {
        let key = |s: &str| if cfg!(target_os = "macos") {
            s.replace("Ctrl+", "⌘").replace("Shift+", "⇧")
        } else {
            s.to_owned()
        };
        let page = |e: &shizuku_core::Entry, icon| {
            row(icon, if e.title.is_empty() { &e.url } else { &e.title }, display_host(&e.url), Action::Open(e.url.clone()))
        };
        let on = |b: bool| if b { "オン" } else { "オフ" };
        match panel {
            Panel::Main => ("", vec![
                row(Icon::Plus, "新しいタブ", &key("Ctrl+T"), Action::NewTab),
                row(Icon::Private, "プライベートタブ", &key("Ctrl+Shift+N"), Action::NewPrivate),
                row(Icon::Undo, "閉じたタブを開く", &key("Ctrl+Shift+T"), Action::Reopen),
                row(Icon::Open, "タブ一覧", &self.tabs.len().to_string(), Action::ShowPanel(Panel::Tabs)),
                row(Icon::Star, "ブックマーク", "", Action::ShowPanel(Panel::Bookmarks)),
                row(Icon::Clock, "履歴", "", Action::ShowPanel(Panel::History)),
                row(Icon::Download, "ダウンロード", "", Action::ShowPanel(Panel::Downloads)),
                row(Icon::Search, "ページ内を検索", &key("Ctrl+F"), Action::Find),
                row(Icon::Gear, "設定", "", Action::ShowPanel(Panel::Settings)),
            ]),
            Panel::Tabs => ("タブ一覧", self.tabs.iter().enumerate().map(|(i, t)| Row {
                on: i == self.active,
                end: Some((Icon::Close, Action::Close(i))),
                ..row(if t.private { Icon::Private } else { Icon::Open }, t.label(), "", Action::Select(i))
            }).collect()),
            Panel::Bookmarks => ("ブックマーク",
                self.store.bookmarks().iter().rev().map(|e| page(e, Icon::StarFilled)).collect()),
            Panel::History => {
                let mut rows: Vec<Row> =
                    self.store.history().iter().rev().take(200).map(|e| page(e, Icon::Clock)).collect();
                if !rows.is_empty() {
                    rows.insert(0, row(Icon::Trash, "履歴をすべて消去", "", Action::ClearHistory));
                }
                ("履歴", rows)
            }
            Panel::Downloads => ("ダウンロード", self.downloads.iter().rev().map(|d| {
                let (icon, note, end) = match d.state {
                    DownloadState::Running => (Icon::Download, format!("{}%", d.percent.max(0)),
                                               Some((Icon::Close, Action::CancelDownload(d.id)))),
                    DownloadState::Done => (Icon::Check, "完了".into(), None),
                    DownloadState::Stopped => (Icon::Close, "中止".into(), None),
                };
                Row { end, ..row(icon, &d.name, &note, Action::Absorb) }
            }).collect()),
            Panel::Settings => {
                let s = self.store.settings();
                ("設定", vec![
                    row(Icon::Search, "検索エンジン", s.engine.name(), Action::NextEngine),
                    row(Icon::Gear, "透明度を下げる", on(s.reduce_transparency), Action::ReduceTransparency),
                    row(Icon::Gear, "動きを減らす", on(s.reduce_motion), Action::ReduceMotion),
                    row(Icon::Plus, "拡大", &key("Ctrl++"), Action::ZoomIn),
                    row(Icon::Undo, "縮小", &key("Ctrl+-"), Action::ZoomOut),
                ])
            }
        }
    }

    fn context_rows(&self) -> Vec<Row> {
        let Some(m) = &self.context else { return Vec::new() };
        let mut rows = Vec::new();
        if !m.link.is_empty() {
            rows.push(row(Icon::Open, "リンクを新しいタブで開く", "", Action::OpenInTab(m.link.clone())));
            rows.push(row(Icon::Check, "リンクをコピー", "", Action::CopyText(m.link.clone())));
        }
        if !m.selection.is_empty() {
            rows.push(row(Icon::Check, "コピー", "", Action::Copy));
        }
        if m.editable {
            rows.push(row(Icon::Close, "切り取り", "", Action::Cut));
            rows.push(row(Icon::Download, "貼り付け", "", Action::Paste));
            rows.push(row(Icon::Check, "すべて選択", "", Action::SelectAll));
        }
        if rows.is_empty() {
            rows.push(row(Icon::Back, "戻る", "", Action::Back));
            rows.push(row(Icon::Forward, "進む", "", Action::Forward));
            rows.push(row(Icon::Reload, "再読み込み", "", Action::Reload));
            rows.push(row(Icon::Star, "ブックマーク", "", Action::Bookmark));
        }
        rows
    }

    fn panel(&mut self, c: &mut Canvas, w: f32, h: f32, menu: Rect) {
        let t = self.open.value;
        let shown = self.panel.unwrap_or(self.shown_panel);
        let context = self.context.is_some();
        let (title, rows) = if context { ("", self.context_rows()) } else { self.panel_rows(shown) };
        let head = if title.is_empty() { 8.0 } else { 48.0 };
        let content = rows.len().max(1) as f32 * ROW;
        let width = if context { 270.0 } else { 340.0f32 }.min(w - 28.0);
        let height = (head + content + 8.0).min(h - 160.0).max(100.0);
        let to = match &self.context {
            Some(m) => Rect::new(m.at.0.min(w - width - 10.0).max(10.0), m.at.1.min(h - height - 10.0).max(10.0), width, height),
            None => Rect::new((menu.x + menu.w - width).max(14.0).min(w - width - 14.0), menu.y - 14.0 - height, width, height),
        };
        let from = match &self.context {
            Some(m) => Rect::new(m.at.0, m.at.1, 20.0, 20.0),
            None => menu,
        };
        let r = from.lerp(&to, t);
        self.glass(r, self.tokens.panel_radius, self.tokens.frost_panel, (t * 3.0).clamp(0.0, 1.0));
        self.hits.push((r, Action::Absorb));
        // Contents appear once the glass has nearly reached its size.
        let alpha = ((t - 0.55) / 0.4).clamp(0.0, 1.0);
        if alpha <= 0.0 {
            return;
        }
        if !title.is_empty() {
            let back = Rect::new(r.x + 8.0, r.y + 7.0, 36.0, 36.0);
            self.icon_button(c, back, Icon::Back, Action::ShowPanel(Panel::Main), true, alpha);
            c.text(title, Rect::new(r.x + 48.0, r.y + 7.0, r.w - 60.0, 36.0), 15.0, true, alpha);
        }
        if rows.is_empty() {
            c.text("まだ何もありません", Rect::new(r.x + 24.0, r.y + head, r.w - 40.0, ROW), TEXT, false, 0.6 * alpha);
        }
        let room = r.h - head - 8.0;
        self.panel_overflow = (content - room).max(0.0);
        self.panel_scroll = self.panel_scroll.clamp(0.0, self.panel_overflow);
        for (i, item) in rows.into_iter().enumerate() {
            let y = i as f32 * ROW - if context { 0.0 } else { self.panel_scroll };
            // Rows fade at the edges instead of being cut.
            let edge = ((y + ROW * 0.5) / (ROW * 0.5)).min((room - y - ROW * 0.5) / (ROW * 0.5)).clamp(0.0, 1.0);
            if edge > 0.0 {
                self.draw_row(c, Rect::new(r.x + 8.0, r.y + head + y, r.w - 16.0, ROW), item, alpha * edge);
            }
        }
    }

    fn dialog(&mut self, c: &mut Canvas, w: f32, h: f32) {
        let Some(i) = self.question() else { return };
        let q = &self.questions[i];
        let host = display_host(&q.origin).trim_end_matches('/').to_owned();
        let (title, text, yes, no, input) = match &q.ask {
            Ask::Permission { what, .. } | Ask::Media { what, .. } =>
                (format!("{host} が許可を求めています"), format!("{what}の使用を許可しますか？"), "許可", "許可しない", false),
            Ask::Alert { text, .. } => (format!("{host} からのメッセージ"), text.clone(), "OK", "", false),
            Ask::Confirm { text, .. } => (format!("{host} からの確認"), text.clone(), "OK", "キャンセル", false),
            Ask::Prompt { text, .. } => (format!("{host} への入力"), text.clone(), "OK", "キャンセル", true),
            Ask::Leave { .. } => ("このページを離れますか？".into(), "入力した内容は失われる可能性があります".into(),
                                  "離れる", "とどまる", false),
        };
        // Wrap by hand: Japanese text has no spaces to break at.
        let mut lines: Vec<String> = vec![String::new()];
        for ch in text.chars() {
            let line = lines.last_mut().unwrap();
            if ch == '\n' || (c.measure(line, TEXT) > 350.0) {
                lines.push(if ch == '\n' { String::new() } else { ch.to_string() });
            } else {
                line.push(ch);
            }
            if lines.len() > 8 {
                break;
            }
        }
        let height = 66.0 + lines.len() as f32 * 22.0 + if input { 54.0 } else { 0.0 } + 62.0;
        let r = Rect::new((w - 430.0) / 2.0, (h - height) * 0.4, 430.0, height);
        // Nothing behind the dialog can be clicked while it waits.
        self.hits.push((Rect::new(0.0, 56.0, w, h), Action::Absorb));
        self.glass(r, self.tokens.panel_radius, self.tokens.frost_panel, 1.0);
        c.text(&title, Rect::new(r.x + 26.0, r.y + 18.0, 378.0, 30.0), 16.0, true, 1.0);
        for (n, line) in lines.iter().enumerate() {
            c.text(line, Rect::new(r.x + 26.0, r.y + 54.0 + n as f32 * 22.0, 382.0, 22.0), TEXT, false, 0.85);
        }
        if input {
            let area = Rect::new(r.x + 26.0, r.y + 64.0 + lines.len() as f32 * 22.0, 378.0, 38.0);
            c.round_rect(area, 12.0, Tone::Highlight, 1.0);
            self.draw_field(c, Rect::new(area.x + 14.0, area.y, area.w - 28.0, area.h), Focus::Dialog, "");
        }
        let y = r.y + r.h - 56.0;
        self.button(c, Rect::new(r.x + r.w - 146.0, y, 120.0, 38.0), yes, Action::Answer(true), true);
        if !no.is_empty() {
            self.button(c, Rect::new(r.x + r.w - 278.0, y, 120.0, 38.0), no, Action::Answer(false), false);
        }
    }
}
