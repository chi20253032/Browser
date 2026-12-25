//! Lays out and draws the glass. Everything is in logical pixels.
use crate::app::ai::Input;
use crate::app::{Action, App, Focus, Panel, Pick};
use crate::canvas::{Canvas, Icon, Rect, Tone};
use crate::engine::{Ask, DownloadState};
use shizuku_core::{Bright, Look};
use shizuku_core::store::Shields;
use shizuku_core::theme::{HUES, Theme};
use crate::field::Field;
use shizuku_core::display_host;
use shizuku_glass::Shape;

const TEXT: f32 = 14.0;
const SMALL: f32 = 12.0;
const ROW: f32 = 40.0;
/// Tabs and toolbar; the page starts below.
pub const HEADER: f32 = 92.0;
const TABS: f32 = 44.0;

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
    /// Running text instead of something to press.
    plain: bool,
}

fn row(icon: Icon, text: &str, note: &str, action: Action) -> Row {
    Row { icon: Some(icon), text: text.into(), note: note.into(), action, end: None, on: false, plain: false }
}

fn heading(text: &str) -> Row {
    Row { icon: None, text: text.into(), note: String::new(), action: Action::Absorb, end: None, on: false, plain: false }
}

/// What a panel is for; each look gives it a material.
#[derive(Clone, Copy, PartialEq)]
enum Part {
    /// Behind the tabs.
    Frame,
    /// The toolbar and the tab that belongs to it.
    Bar,
    /// The address field.
    Field,
    Button,
    /// The one button that stands out.
    Main,
    Card,
    /// Menus and dialogs, above everything else.
    Panel,
}

/// Lines of at most `width`; Japanese text has no spaces to break at.
fn wrap(c: &mut Canvas, text: &str, width: f32, most: usize) -> Vec<String> {
    let mut lines: Vec<String> = vec![String::new()];
    for ch in text.chars() {
        let line = lines.last_mut().unwrap();
        if ch == '\n' || c.measure(line, TEXT) > width {
            if lines.len() == most {
                break;
            }
            lines.push(if ch == '\n' { String::new() } else { ch.to_string() });
        } else {
            line.push(ch);
        }
    }
    lines
}

/// Height of the line above a side panel.
pub const SIDE_TITLE: f32 = 40.0;

/// Seconds until glass that appears is all there.
pub const ARRIVAL: f32 = 0.22;

impl App {
    fn expressive(&self) -> bool {
        self.store.settings().look == Look::Expressive
    }

    fn put(&mut self, r: Rect, radius: f32, part: Part, opacity: f32) {
        let (layer, frost, shadow) = match part {
            Part::Frame => (0, 1.0, 0.0),
            Part::Bar => (1, 1.0, 0.4),
            Part::Field | Part::Button | Part::Main | Part::Card => (2, 1.0, 1.0),
            Part::Panel => (3, 1.0, 1.0),
        };
        let mut shape = Shape {
            x: r.x, y: r.y, w: r.w, h: r.h, radius, frost, opacity, shadow, layer, fill: None,
            shade: if matches!(part, Part::Frame) { 0.09 } else { 0.0 },
        };
        if self.expressive() {
            let t: Theme = self.theme;
            let (fill, shadow) = match part {
                Part::Frame => (t.surface_container, 0.0),
                Part::Bar => (t.surface, 0.0),
                Part::Field => (t.surface_high, 0.0),
                Part::Button => (t.primary_container, 0.0),
                Part::Main => (t.tertiary_container, 0.0),
                Part::Card => (t.surface, 0.5),
                Part::Panel => (t.surface, 0.9),
            };
            shape.fill = Some(fill);
            shape.shadow = shadow;
        }
        self.shapes.push(shape);
    }

    fn hover(&self, r: Rect) -> bool {
        r.contains(self.mouse)
    }

    /// A button gives way while held: glass swells, Material changes its shape.
    fn button_shape(&mut self, r: Rect, radius: f32, part: Part, action: &Action) -> Rect {
        let held = if self.pressed.as_ref() == Some(action) { self.press.value } else { 0.0 };
        if self.expressive() {
            self.put(r, lerp(radius, 9.0, held).max(4.0), part, 1.0);
            r
        } else {
            let more = held * self.tokens.press_grow / r.w.max(r.h) / 2.0;
            let r = Rect::new(r.x - r.w * more, r.y - r.h * more, r.w * (1.0 + 2.0 * more), r.h * (1.0 + 2.0 * more));
            self.put(r, radius * (1.0 + 2.0 * more), part, 1.0);
            r
        }
    }

    fn icon_button(&mut self, c: &mut Canvas, r: Rect, icon: Icon, action: Action, enabled: bool) {
        if enabled {
            if self.hover(r) {
                c.round_rect(r.inset(3.0), if self.expressive() { 11.0 } else { r.h }, Tone::Highlight, 1.0);
            }
            self.hits.push((r, action));
        }
        c.icon(icon, r.center(), 20.0, Tone::Ink, if enabled { 0.95 } else { 0.3 });
    }

    fn draw_field(&mut self, c: &mut Canvas, area: Rect, focus: Focus, hint: &str) {
        let f = &match focus {
            Focus::Find => &self.find,
            Focus::Dialog => &self.input,
            Focus::Secret => &self.secret,
            _ => &self.address,
        }.visible();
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
        let f = self.field()?.visible();
        let x = c.measure(&f.text[..f.cursor], TEXT) - field_scroll(c, &f, area.w);
        Some(Rect::new(area.x + x, area.y, 2.0, area.h))
    }

    pub fn build(&mut self, c: &mut Canvas, w: f32, h: f32) {
        if self.tab().url.is_empty() && self.tab().error.is_none() {
            self.plain_background(w, h);
            self.home(c, w, h);
        }
        self.put(Rect::new(-60.0, -60.0, w + 120.0, HEADER + 60.0), 0.0, Part::Frame, 1.0);
        self.put(Rect::new(-60.0, TABS, w + 120.0, HEADER - TABS), 0.0, Part::Bar, 1.0);
        self.hits.push((Rect::new(0.0, 0.0, w, HEADER), Action::Absorb));
        self.tab_strip(c, w);
        let (bar, menu) = self.toolbar(c, w);
        let wide = self.side_width(w);
        if wide > 0.0 {
            let r = Rect::new(w - wide, HEADER, wide, SIDE_TITLE);
            self.put(r, 0.0, Part::Bar, 1.0);
            self.hits.push((r, Action::Absorb));
            let name = self.side_name().unwrap_or_default().to_owned();
            c.text(&name, Rect::new(r.x + 16.0, r.y, r.w - 64.0, r.h), TEXT, true, 0.9);
            self.icon_button(c, Rect::new(r.x + r.w - 42.0, r.y + 4.0, 32.0, 32.0), Icon::Close, Action::CloseSide, true);
        }
        if self.find_open {
            self.find_bar(c, w);
        }
        if let Some(error) = self.tab().error.clone() {
            self.plain_background(w, h);
            self.error_card(c, w, h, &error);
        }
        if self.focus == Focus::Address {
            self.suggestion_list(c, bar);
        }
        if self.open.value > 0.01 {
            self.panel(c, w, h, menu);
        }
        if let Some(r) = self.popup_area(w, h) {
            // On a Mac the system's glass would lie on top of the page in it.
            if cfg!(not(target_os = "macos")) {
                self.arrive(c, 0, "", r.inset(-12.0), self.tokens.panel_radius);
                c.fade = 1.0;
            }
            c.erase(r.inset(-12.0), self.tokens.panel_radius);
        }
        else { self.arrived[0] = None }
        self.dialog(c, w, h);
        self.toast(c, w, h);
    }

    /// Glass that comes from nowhere, as on iOS: slightly too large at first, and soon there.
    /// What is drawn next fades in with it.
    fn arrive(&mut self, c: &mut Canvas, slot: usize, what: &str, r: Rect, radius: f32) {
        let now = std::time::Instant::now();
        let since = match &self.arrived[slot] {
            Some((old, since)) if old == what => *since,
            _ => { self.arrived[slot] = Some((what.to_owned(), now)); now }
        };
        let t = if self.store.settings().reduce_motion { 1.0 } else { ((now - since).as_secs_f32() / ARRIVAL).min(1.0) };
        self.arriving |= t < 1.0;
        let shown = t * t * (3.0 - 2.0 * t);
        let scale = 1.0 + 0.058 * (1.0 - shown.powf(0.6));
        let (cx, cy) = r.center();
        let now = Rect::new(cx - r.w * scale / 2.0, cy - r.h * scale / 2.0, r.w * scale, r.h * scale);
        if shown > 0.3 { c.erase(now, radius) }
        self.put(now, radius, Part::Panel, shown);
        c.fade = shown;
    }

    /// Material has no wallpaper behind its cards.
    fn plain_background(&mut self, w: f32, h: f32) {
        if self.expressive() {
            self.put(Rect::new(-60.0, HEADER, w + 120.0, h), 0.0, Part::Frame, 1.0);
        }
    }

    fn tab_strip(&mut self, c: &mut Canvas, w: f32) {
        let left = 10.0;
        let each = ((w - left - 60.0) / self.tabs.len() as f32).min(232.0);
        for i in 0..self.tabs.len() {
            let r = Rect::new(left + each * i as f32, 7.0, each, TABS - 7.0);
            let active = i == self.active;
            let hover = self.hover(r);
            if active {
                // It reaches into the toolbar, and the two run together.
                let radius = if self.expressive() { 16.0 } else { 12.0 };
                self.put(Rect::new(r.x, r.y, r.w, r.h + 16.0), radius, Part::Bar, 1.0);
            } else if hover {
                c.round_rect(Rect::new(r.x + 3.0, r.y + 1.0, r.w - 6.0, 31.0), 11.0, Tone::Highlight, 1.0);
            } else if i + 1 != self.active && i + 1 < self.tabs.len() {
                c.round_rect(Rect::new(r.x + r.w - 0.5, r.y + 9.0, 1.0, 16.0), 0.0, Tone::Ink, 0.25);
            }
            self.hits.push((r, Action::Select(i)));
            let (private, loading) = (self.tabs[i].private, self.tabs[i].loading);
            let mut x = r.x + 14.0;
            let middle = r.y + 17.0;
            if (private || loading) && each > 60.0 {
                let icon = if loading { Icon::Sync } else { Icon::Private };
                c.icon(icon, (x + 7.0, middle), 16.0, if loading { Tone::Accent } else { Tone::Ink }, 0.9);
                x += 22.0;
            }
            let close = Rect::new(r.x + r.w - 33.0, middle - 13.0, 26.0, 26.0);
            let closable = active && each > 50.0 || hover && each > 74.0;
            let right = if closable { close.x } else { r.x + r.w - 12.0 };
            let label = self.tabs[i].label().to_owned();
            c.text(&label, Rect::new(x, r.y, right - x, 34.0), 12.5, false, if active { 1.0 } else { 0.8 });
            if closable {
                if self.hover(close) {
                    c.round_rect(close.inset(2.0), 11.0, Tone::Highlight, 1.6);
                }
                c.icon(Icon::Close, close.center(), 13.0, Tone::Ink, 0.85);
                self.hits.push((close, Action::Close(i)));
            }
        }
        let plus = Rect::new(left + each * self.tabs.len() as f32 + 6.0, 9.0, 32.0, 32.0);
        self.icon_button(c, plus, Icon::Plus, Action::NewTab, true);
    }

    /// Returns where the address field and the menu button are, for what opens below them.
    fn toolbar(&mut self, c: &mut Canvas, w: f32) -> (Rect, Rect) {
        let (y, size) = (TABS + 5.0, 38.0);
        let (back, forward, loading) = (self.tab().back, self.tab().forward, self.tab().loading);
        let left = Rect::new(10.0, y, size * 3.0 + 6.0, size);
        if !self.expressive() {
            self.put(left, size / 2.0, Part::Button, 1.0);
        }
        let reload = if loading { Icon::Stop } else { Icon::Reload };
        for (i, (icon, action, on)) in [
            (Icon::Back, Action::Back, back), (Icon::Forward, Action::Forward, forward),
            (reload, Action::Reload, !self.tab().url.is_empty()),
        ].into_iter().enumerate() {
            self.icon_button(c, Rect::new(left.x + 3.0 + size * i as f32, y, size, size), icon, action, on);
        }

        let menu = Rect::new(w - 10.0 - size, y, size, size);
        let toggle = |open: bool, p| if open { Action::ClosePanel } else { Action::ShowPanel(p) };
        let more = toggle(self.panel.is_some_and(|p| p != Panel::Extensions && p != Panel::Downloads), Panel::Main);
        self.button_shape(menu, size / 2.0, Part::Button, &more);
        self.icon_button(c, menu, Icon::More, more, true);
        let mut x = menu.x - 14.0 - size;
        if self.ai.working {
            let r = Rect::new(x, y, size, size);
            self.button_shape(r, size / 2.0, Part::Main, &Action::StopAi);
            self.icon_button(c, r, Icon::Stop, Action::StopAi, true);
            x -= 14.0 + size;
        }
        let puzzle = Rect::new(x, y, size, size);
        let extensions = toggle(self.panel == Some(Panel::Extensions), Panel::Extensions);
        self.button_shape(puzzle, size / 2.0, Part::Main, &extensions);
        self.icon_button(c, puzzle, Icon::Puzzle, extensions, true);
        if !self.downloads.is_empty() {
            x -= 14.0 + size;
            let r = Rect::new(x, y, size, size);
            let action = toggle(self.panel == Some(Panel::Downloads), Panel::Downloads);
            self.button_shape(r, size / 2.0, Part::Button, &action);
            self.icon_button(c, r, Icon::Download, action, true);
        }

        let start = left.x + left.w + 14.0;
        let bar = Rect::new(start, y, x - 14.0 - start, size);
        let editing = self.focus == Focus::Address;
        self.put(bar, if editing && self.expressive() { 14.0 } else { size / 2.0 }, Part::Field, 1.0);
        self.address_field(c, bar, editing);
        if loading {
            let to = lerp(0.0, w, self.tab().progress.clamp(0.03, 1.0));
            if self.expressive() && !self.store.settings().reduce_motion {
                c.wave(8.0, to, HEADER - 4.0, -self.clock * 7.0, Tone::Accent);
            } else {
                c.round_rect(Rect::new(0.0, HEADER - 3.0, to, 3.0), 1.5, Tone::Accent, 1.0);
            }
        }
        (bar, menu)
    }

    fn address_field(&mut self, c: &mut Canvas, bar: Rect, editing: bool) {
        let url = self.tab().url.clone();
        let host = display_host(&url).to_owned();
        let icon_at = (bar.x + 20.0, bar.center().1);
        let hint = "検索またはアドレスを入力";
        if editing {
            self.hits.push((bar, Action::Absorb));
            c.icon(Icon::Search, icon_at, 16.0, Tone::Ink, 0.7);
            self.draw_field(c, Rect::new(bar.x + 38.0, bar.y, bar.w - 56.0, bar.h), Focus::Address, hint);
            return;
        }
        self.hits.push((bar, Action::EditAddress));
        if self.hover(bar) {
            c.round_rect(bar, bar.h / 2.0, Tone::Highlight, 0.5);
        }
        if url.is_empty() {
            c.icon(Icon::Search, icon_at, 16.0, Tone::Ink, 0.7);
            c.text(hint, Rect::new(bar.x + 38.0, bar.y, bar.w - 56.0, bar.h), TEXT, false, 0.55);
            return;
        }
        let mut x = bar.x + 38.0;
        let local = ["localhost", "127.0.0.1", "[::1]"].iter().any(|l| host.starts_with(l));
        if url.starts_with("http://") && !local {
            let note = "安全ではありません";
            let nw = c.measure(note, SMALL);
            c.round_rect(Rect::new(bar.x + 6.0, bar.y + 6.0, nw + 20.0, bar.h - 12.0), 13.0, Tone::Highlight, 1.0);
            c.text(note, Rect::new(bar.x + 16.0, bar.y, nw + 4.0, bar.h), SMALL, false, 0.95);
            x = bar.x + nw + 38.0;
        } else {
            let secure = url.starts_with("https://") && self.tab().error.is_none();
            c.icon(if secure { Icon::Lock } else { Icon::Open }, icon_at, 15.0, Tone::Ink, 0.75);
        }
        // The site stands out from the rest of the address.
        let right = bar.x + bar.w - 44.0;
        let rest = url.split_once("://").filter(|(s, _)| s.starts_with("http")).and_then(|(_, r)| r.find('/').map(|i| &r[i..])).filter(|r| *r != "/").unwrap_or("");
        let hw = c.measure(&host, TEXT);
        c.text(&host, Rect::new(x, bar.y, (hw + 1.0).min(right - x), bar.h), TEXT, false, 1.0);
        c.text(rest, Rect::new(x + hw, bar.y, (right - x - hw).max(0.0), bar.h), TEXT, false, 0.55);
        let star = if self.store.is_bookmarked(&url) { Icon::StarFilled } else { Icon::Star };
        let can_save = url.starts_with("http") || url.starts_with("file");
        self.icon_button(c, Rect::new(right + 4.0, bar.y, 38.0, bar.h), star, Action::Bookmark, can_save);
    }

    fn find_bar(&mut self, c: &mut Canvas, w: f32) {
        let r = Rect::new(w - 390.0 - 24.0, HEADER + 16.0, 390.0, 44.0);
        c.erase(r, 22.0);
        self.put(r, 22.0, Part::Card, 1.0);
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
            self.icon_button(c, Rect::new(r.x + 276.0 + 36.0 * i as f32, r.y + 4.0, 36.0, 36.0), icon, action, true);
        }
    }

    fn home(&mut self, c: &mut Canvas, w: f32, h: f32) {
        let private = self.tab().private;
        let (title, note) = if private {
            ("プライベートタブ", "履歴とCookieは、最後のプライベートタブを閉じると消えます")
        } else {
            ("Shizuku", "")
        };
        let top = HEADER + (h - HEADER) * 0.14;
        let tw = c.measure(title, 40.0) * 1.08;
        let wide = (w - 80.0).min(560.0);
        let card = Rect::new((w - wide) / 2.0 - 20.0, top - 14.0, wide + 40.0, if private { 176.0 } else { 154.0 });
        self.put(card, 32.0, Part::Card, 1.0);
        c.text(title, Rect::new((w - tw) / 2.0, top, tw + 20.0, 56.0), 40.0, true, 1.0);
        let search = Rect::new((w - wide) / 2.0, top + 68.0, wide, 52.0);
        c.round_rect(search, if self.hover(search) && self.expressive() { 16.0 } else { 26.0 }, Tone::Highlight,
                     if self.hover(search) { 1.0 } else { 0.7 });
        c.icon(Icon::Search, (search.x + 28.0, search.center().1), 20.0, Tone::Ink, 0.8);
        c.text("検索またはアドレスを入力", Rect::new(search.x + 52.0, search.y, wide - 80.0, 52.0), 15.0, false, 0.65);
        self.hits.push((search, Action::EditAddress));
        if !note.is_empty() {
            let nw = c.measure(note, SMALL).min(wide);
            c.text(note, Rect::new((w - nw) / 2.0, search.y + 58.0, nw + 2.0, 24.0), SMALL, false, 0.75);
            return;
        }
        let marks: Vec<(String, String)> =
            self.store.bookmarks().iter().rev().take(8).map(|e| (e.title.clone(), e.url.clone())).collect();
        if marks.is_empty() {
            return;
        }
        // One sheet for all shortcuts, four to a row.
        let columns = marks.len().min(4) as f32;
        let (tw, th) = ((wide / 4.0).min(140.0), 112.0);
        let lines = marks.len().div_ceil(4) as f32;
        let sheet = Rect::new((w - columns * tw) / 2.0 - 12.0, card.y + card.h + 24.0, columns * tw + 24.0, lines * th + 20.0);
        self.put(sheet, 28.0, Part::Card, 1.0);
        for (i, (title, url)) in marks.into_iter().enumerate() {
            let r = Rect::new(sheet.x + 12.0 + (i % 4) as f32 * tw, sheet.y + 10.0 + (i / 4) as f32 * th, tw, th);
            let action = Action::Open(url.clone());
            let hover = self.hover(r);
            if hover {
                c.round_rect(r.inset(3.0), 20.0, Tone::Highlight, 0.8);
            }
            let host = display_host(&url);
            let initial: String = host.chars().next().unwrap_or('•').to_uppercase().collect();
            let middle = (r.x + tw / 2.0, r.y + 40.0);
            if self.expressive() {
                c.cookie(middle, if hover { 28.0 } else { 25.0 }, [4.0, 8.0, 6.0, 12.0][i % 4], Tone::Accent, 1.0);
            } else {
                c.round_rect(Rect::new(middle.0 - 24.0, middle.1 - 24.0, 48.0, 48.0), 24.0, Tone::Accent, 0.9);
            }
            let iw = c.measure(&initial, 20.0);
            c.on_accent = true;
            c.text(&initial, Rect::new(middle.0 - iw / 2.0, middle.1 - 20.0, iw + 6.0, 40.0), 20.0, true, 1.0);
            c.on_accent = false;
            let name = if title.is_empty() { host } else { &title };
            let nw = c.measure(name, SMALL).min(tw - 16.0);
            c.text(name, Rect::new(middle.0 - nw / 2.0, r.y + 74.0, nw + 1.0, 22.0), SMALL, false, 0.95);
            self.hits.push((r, action));
        }
    }

    fn error_card(&mut self, c: &mut Canvas, w: f32, h: f32, error: &str) {
        let r = Rect::new((w - 420.0) / 2.0, HEADER + (h - HEADER) * 0.35 - 80.0, 420.0, 160.0);
        c.erase(r, 26.0);
        self.put(r, 26.0, Part::Card, 1.0);
        self.hits.push((r, Action::Absorb));
        c.text("このページを開けません", Rect::new(r.x + 26.0, r.y + 18.0, 370.0, 30.0), 17.0, true, 1.0);
        c.text(error, Rect::new(r.x + 26.0, r.y + 52.0, 370.0, 24.0), 13.0, false, 0.75);
        self.button(c, Rect::new(r.x + r.w - 146.0, r.y + 104.0, 120.0, 38.0), "再読み込み", Action::Reload, true);
    }

    fn button(&mut self, c: &mut Canvas, r: Rect, label: &str, action: Action, main: bool) {
        let held = if self.pressed.as_ref() == Some(&action) { self.press.value } else { 0.0 };
        let (g, radius) = if self.expressive() {
            (r, lerp(r.h / 2.0, 9.0, held))
        } else {
            (r.inset(-3.0 * held), r.h / 2.0 + 3.0 * held)
        };
        c.round_rect(g, radius, if main { Tone::Accent } else { Tone::Highlight }, 1.0);
        if self.hover(r) {
            c.round_rect(g, radius, Tone::Highlight, 0.6);
        }
        let tw = c.measure(label, TEXT);
        c.on_accent = main;
        c.text(label, Rect::new(r.x + (r.w - tw) / 2.0, r.y, tw + 8.0, r.h), TEXT, true, 1.0);
        c.on_accent = false;
        self.hits.push((r, action));
    }

    fn suggestion_list(&mut self, c: &mut Canvas, bar: Rect) {
        let items = self.suggestions();
        let wish = self.can_wish();
        if items.is_empty() && !wish {
            return;
        }
        let r = Rect::new(bar.x, bar.y + bar.h + 8.0, bar.w, (items.len() + wish as usize) as f32 * ROW + 16.0);
        c.erase(r, 22.0);
        self.put(r, 22.0, Part::Panel, 1.0);
        self.hits.push((r, Action::Absorb));
        if wish {
            let text = self.address.text.trim().to_owned();
            let mut item = row(Icon::Brush, &format!("AIに頼む: {text}"), self.ai.brain_name(), Action::Wish(text));
            item.on = self.suggestion == Some(items.len());
            self.draw_row(c, Rect::new(r.x + 8.0, r.y + 8.0 + items.len() as f32 * ROW, r.w - 16.0, ROW), item, 1.0);
        }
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
        if item.plain {
            c.text(&item.text, Rect::new(r.x + 14.0, r.y, r.w - 20.0, r.h), TEXT, false, alpha);
            return;
        }
        let Some(icon) = item.icon else {
            c.text(&item.text, Rect::new(r.x + 14.0, r.y + 8.0, r.w - 28.0, r.h - 8.0), SMALL, true, 0.65 * alpha);
            return;
        };
        if self.expressive() {
            // Material groups rows as separate tiles.
            c.round_rect(Rect::new(r.x, r.y + 1.0, r.w, r.h - 2.0), 10.0, Tone::Highlight, 0.4 * alpha);
        }
        if item.on {
            c.round_rect(r.inset(1.0), 16.0, Tone::Accent, 0.22 * alpha);
        }
        if self.hover(r) {
            c.round_rect(r.inset(1.0), 16.0, Tone::Highlight, alpha);
        }
        c.icon(icon, (r.x + 22.0, r.center().1), 17.0, Tone::Ink, 0.85 * alpha);
        let left = r.x + 44.0;
        let mut right = r.x + r.w - 12.0;
        self.hits.push((r, item.action));
        if let Some((icon, action)) = item.end {
            right -= 26.0;
            let e = Rect::new(right, r.y + 6.0, 28.0, 28.0);
            if self.hover(e) {
                c.round_rect(e, 14.0, Tone::Highlight, alpha);
            }
            c.icon(icon, e.center(), 15.0, Tone::Ink, 0.8 * alpha);
            self.hits.push((e, action));
        }
        if !item.note.is_empty() {
            let nw = c.measure(&item.note, SMALL).min((right - left) * 0.45);
            c.text(&item.note, Rect::new(right - nw, r.y, nw + 1.0, r.h), SMALL, false, 0.6 * alpha);
            right -= nw + 12.0;
        }
        c.text(&item.text, Rect::new(left, r.y, right - left, r.h), TEXT, false, alpha);
    }

    fn shielded(&self) -> bool {
        self.store.settings().shield == Shields::On
    }

    fn command_rows(&self) -> Vec<Row> {
        self.commands().into_iter().map(|(id, command)| {
            row(Icon::Puzzle, &command.title, &keys_shown(&command.key), Action::RunCommand(id, command.id))
        }).collect()
    }

    fn panel_rows(&self, panel: Panel) -> (&'static str, Vec<Row>) {
        let key = keys_shown;
        let page = |e: &shizuku_core::Entry, icon| {
            row(icon, if e.title.is_empty() { &e.url } else { &e.title },
                if e.folder.is_empty() { display_host(&e.url) } else { &e.folder }, Action::Open(e.url.clone()))
        };
        let on = |b: bool| if b { "オン" } else { "オフ" };
        match panel {
            Panel::Main => ("", vec![
                row(Icon::Plus, "新しいタブ", &key("Ctrl+T"), Action::NewTab),
                row(Icon::Private, "プライベートタブ", &key("Ctrl+Shift+N"), Action::NewPrivate),
                row(Icon::Undo, "閉じたタブを開く", &key("Ctrl+Shift+T"), Action::Reopen),
                row(Icon::Brush, "AIに頼む", &key("Ctrl+K"), Action::ShowPanel(Panel::Ai)),
                row(Icon::Open, "タブ一覧", &self.tabs.len().to_string(), Action::ShowPanel(Panel::Tabs)),
                row(Icon::Star, "ブックマーク", "", Action::ShowPanel(Panel::Bookmarks)),
                row(Icon::Clock, "履歴", "", Action::ShowPanel(Panel::History)),
                row(Icon::Download, "ダウンロード", "", Action::ShowPanel(Panel::Downloads)),
                row(Icon::Puzzle, "拡張機能", "", Action::ShowPanel(Panel::Extensions)),
                row(Icon::Search, "ページ内を検索", &key("Ctrl+F"), Action::Find),
                row(Icon::Lock, "パスワード", "", Action::OpenPasswords),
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
            Panel::Downloads => {
                let mut rows: Vec<Row> = self.downloads.iter().rev().filter(|d| d.state != DownloadState::Done || d.private).map(|d| {
                    let (icon, note, end) = match d.state {
                        DownloadState::Running => (Icon::Download, format!("{}%", d.percent.max(0)),
                                                   Some((Icon::Close, Action::CancelDownload(d.id)))),
                        DownloadState::Done => (Icon::Check, "フォルダーを開く".into(), None),
                        DownloadState::Stopped => (Icon::Close, "中止".into(), None),
                    };
                    let action = if d.state == DownloadState::Done { Action::Reveal(d.path.clone()) } else { Action::Absorb };
                    Row { end, ..row(icon, crate::app::file_name(&d.path), &note, action) }
                }).collect();
                let saved = self.store.downloads();
                rows.extend(saved.iter().rev().map(|d| {
                    row(Icon::Check, crate::app::file_name(&d.path), "フォルダーを開く", Action::Reveal(d.path.clone()))
                }));
                if !saved.is_empty() {
                    rows.push(row(Icon::Trash, "一覧を消去（ファイルは残ります）", "", Action::ClearDownloads));
                }
                ("ダウンロード", rows)
            }
            Panel::Extensions => {
                let mut rows = self.command_rows();
                if !rows.is_empty() {
                    rows.insert(0, heading("このページで使う"));
                }
                if !self.extensions.list().is_empty() {
                    rows.push(heading("追加済み（押すとオン／オフ）"));
                }
                rows.extend(self.extensions.list().iter().map(|e| {
                    let active = self.extensions.is_on(&e.id);
                    Row {
                        end: Some((Icon::Trash, Action::RemoveExtension(e.id.clone()))),
                        ..row(Icon::Puzzle, &e.name, on(active), Action::ToggleExtension(e.id.clone()))
                    }
                }));
                let more: Vec<_> =
                    self.gallery.iter().filter(|e| self.extensions.get(&e.id).is_none()).collect();
                if !more.is_empty() {
                    rows.push(heading("付属の拡張機能"));
                }
                rows.extend(more.iter().map(|e| row(Icon::Plus, &e.name, "追加", Action::AddGallery(e.id.clone()))));
                if self.chrome.works() {
                    rows.push(heading("Chrome拡張機能（押すと開く）"));
                    if let Some(id) = crate::chrome::store_id(&self.tab().url) && self.chrome.get(id).is_none() {
                        rows.push(row(Icon::Plus, "このページの拡張機能を追加", "", Action::AddFromStore(id.to_owned())));
                    }
                    for e in &self.chrome.list {
                        rows.push(Row {
                            end: Some((Icon::Trash, Action::RemoveChrome(e.id.clone()))),
                            ..row(Icon::Puzzle, &e.name, &if e.on { self.badge(&e.id) } else { "オフ".into() },
                                  if e.on { Action::OpenChrome(e.id.clone()) } else { Action::ToggleChrome(e.id.clone()) })
                        });
                        if e.on {
                            if e.options.is_some() { rows.push(row(Icon::Gear, "└ 設定", "", Action::ChromeOptions(e.id.clone()))) }
                            rows.push(row(Icon::Close, "└ オフにする", "", Action::ToggleChrome(e.id.clone())));
                        }
                    }
                    rows.push(row(Icon::Open, "Chromeウェブストアを開く", "", Action::Open("https://chromewebstore.google.com/".into())));
                    rows.push(row(Icon::Open, "ファイルから（.crx）", "", Action::Pick(Pick::ChromeFile)));
                    rows.push(row(Icon::Folder, "フォルダーから", "", Action::Pick(Pick::ChromeFolder)));
                }
                rows.push(heading("Shizukuの拡張機能を自分で追加"));
                rows.push(row(Icon::Open, "ファイルから（.shizuku）", "", Action::Pick(Pick::ExtensionFile)));
                rows.push(row(Icon::Folder, "開発中のフォルダーから", "", Action::Pick(Pick::ExtensionFolder)));
                ("拡張機能", rows)
            }
            Panel::Moving => {
                let mut rows = vec![heading("ブックマークと履歴")];
                rows.extend(self.browsers.iter().map(|b| {
                    row(Icon::Undo, &b.name, "取り込む", Action::MoveFrom(b.profile.clone()))
                }));
                rows.push(row(Icon::Open, "書き出したHTMLファイルから", "", Action::Pick(Pick::BookmarkFile)));
                rows.push(heading("パスワード"));
                rows.push(row(Icon::Lock, "書き出したCSVファイルから", "", Action::Pick(Pick::PasswordFile)));
                ("引っ越し", rows)
            }
            Panel::Ai => {
                let mut rows: Vec<Row> = self.ai_lines().into_iter().map(|(text, small)| Row { plain: !small, ..heading(&text) }).collect();
                if self.ai.working {
                    rows.push(row(Icon::Stop, "止める", "作業中…", Action::StopAi));
                } else {
                    rows.push(row(Icon::Plus, if rows.is_empty() { "AIに頼む" } else { "続けて頼む" }, self.ai.brain_name(), Action::AskAi));
                    if let Some(text) = self.ai_answer() { rows.push(row(Icon::Check, "回答をコピー", "", Action::CopyText(text))) }
                    if !self.ai.steps.is_empty() { rows.push(row(Icon::Star, "この手順を保存（次からAIなしで速く実行）", "", Action::AiInput(Input::Name))) }
                    let saved = shizuku_core::agent::saved(&self.ai.folder);
                    if !saved.is_empty() { rows.push(heading("保存した手順（押すと実行）")) }
                    rows.extend(saved.into_iter().map(|n| Row {
                        end: Some((Icon::Trash, Action::ForgetSaved(n.clone()))), ..row(Icon::Reload, &n, "", Action::RunSaved(n.clone()))
                    }));
                    rows.push(row(Icon::Gear, "AIの設定", "", Action::ShowPanel(Panel::AiSettings)));
                }
                ("AI", rows)
            }
            Panel::AiSettings => ("AIの設定", vec![
                heading("どのAIを使うか"),
                row(Icon::Brush, "モデル", self.ai.brain_name(), Action::NextModel),
                row(Icon::Lock, "Anthropic APIキー", "入力", Action::AiInput(Input::Key)),
                row(Icon::Folder, "このPCの中のAIを使う", "", Action::AiInput(Input::Local)),
                heading("まかせ方"),
                row(Icon::Check, "確認なしで全部まかせる", on(self.ai.free()), Action::ToggleFree),
                row(Icon::Lock, "AIが入力できるカード", "登録", Action::AiInput(Input::Card)),
                heading("Claudeなど、ほかのAIからの操作"),
                row(Icon::Open, "ほかのAIに操作を許可", on(self.ai.others_allowed()), Action::AllowOthers),
                row(Icon::Check, "接続設定をコピー", "MCP", Action::CopyLink),
                heading("スマホ"),
                row(Icon::Open, "スマホとつなぐ・外からClaudeで操作", "", Action::ShowPanel(Panel::Phones)),
                heading("記録"),
                row(Icon::Clock, "AIがした操作の記録を見る", "", Action::Reveal(self.ai.folder.join("log.tsv").to_string_lossy().into_owned())),
            ]),
            Panel::Phones => {
                let mut rows = vec![
                    heading("このPCのAIから、スマホのShizukuを操作"),
                    row(Icon::Open, "スマホの操作", on(self.ai.phones_on()), Action::TogglePhones),
                ];
                if self.ai.phones_on() {
                    rows.push(row(Icon::Plus, "スマホを追加", "QRコード", Action::Invite));
                    rows.extend(self.ai.phones().into_iter().map(|p| Row {
                        end: Some((Icon::Trash, Action::ForgetPhone(p.id))),
                        ..row(Icon::Check, &p.name, if p.here { "接続中" } else { "つながっていません" }, Action::Absorb)
                    }));
                }
                rows.extend([
                    heading("外のClaudeアプリから、このPCを操作"),
                    row(Icon::Open, "外からの操作", self.ai.relay_state(), Action::ToggleRelay),
                    row(Icon::Lock, "① 中継の鍵をコピー", "", Action::RelayKey),
                    row(Icon::Plus, "② 自分の中継を作る", "Cloudflare", Action::OpenInTab(crate::app::ai::DEPLOY.into())),
                    row(Icon::Search, "③ 中継のアドレスを入れる", "", Action::AiInput(Input::Relay)),
                    row(Icon::Private, "④ ログイン番号を出す", "", Action::RelayLogin),
                ]);
                if !self.ai.relay_url().is_empty() {
                    rows.push(row(Icon::Check, "Claudeに入れるアドレスをコピー", "", Action::CopyText(format!("{}/mcp", self.ai.relay_url()))));
                    rows.push(row(Icon::Trash, "つないだAIをすべて取り消す", "", Action::RelayRevoke));
                }
                if let Some(p) = self.ai.relay_problem() { rows.extend(crate::app::ai::fold(&format!("⚠ {p}"), 22.0).iter().map(|l| heading(l))) }
                ("スマホとつなぐ", rows)
            }
            Panel::Passwords => ("パスワード（押すとコピー）", self.vault.all().iter().enumerate().map(|(i, p)| Row {
                end: Some((Icon::Trash, Action::RemovePassword(i))),
                ..row(Icon::Lock, display_host(&p.url), &p.user, Action::CopyPassword(i))
            }).collect()),
            Panel::Settings => {
                let s = self.store.settings();
                let folder = if s.sync_folder.is_empty() { "オフ" } else { crate::app::file_name(&s.sync_folder) };
                let mut rows = vec![
                    heading("見た目"),
                    row(Icon::Brush, "デザイン", if self.expressive() { "M3 Expressive" } else { "ガラス" }, Action::NextLook),
                    row(Icon::Gear, "明るさ", match s.bright { Bright::Auto => "自動", Bright::Light => "明るい", Bright::Dark => "暗い" }, Action::NextBright),
                ];
                if self.expressive() {
                    rows.push(row(Icon::Brush, "色", HUES[s.colour % HUES.len()].0, Action::NextColour));
                } else {
                    rows.push(row(Icon::Gear, "透明度を下げる", on(s.reduce_transparency), Action::ReduceTransparency));
                }
                rows.extend([
                    row(Icon::Gear, "動きを減らす", on(s.reduce_motion), Action::ReduceMotion),
                    row(Icon::Plus, "ページを拡大", &key("Ctrl++"), Action::ZoomIn),
                    row(Icon::Undo, "ページを縮小", &key("Ctrl+-"), Action::ZoomOut),
                    heading("広告・追跡ブロック"),
                    row(Icon::Private, "ブロック", on(self.shielded()), Action::ToggleShield),
                ]);
                if self.shielded() && self.tab().url.starts_with("http") {
                    let trusted = s.trusted.iter().any(|h| h == display_host(&self.tab().url));
                    rows.push(row(Icon::Lock, display_host(&self.tab().url),
                                  &if trusted { "許可中".into() } else { format!("{}件をブロック", self.blocked()) }, Action::TrustSite));
                }
                rows.extend([
                    heading("Shizukuに切り替える"),
                    row(Icon::Undo, "ほかのブラウザから引っ越す", "", Action::ShowPanel(Panel::Moving)),
                    row(Icon::Check, "既定のブラウザにする", "", Action::MakeDefault),
                    heading("AI"),
                    row(Icon::Brush, "AIの設定", "", Action::ShowPanel(Panel::AiSettings)),
                    heading("検索と同期"),
                    row(Icon::Search, "検索エンジン", s.engine.name(), Action::NextEngine),
                    row(Icon::Sync, "同期フォルダー", folder,
                        if s.sync_folder.is_empty() { Action::Pick(Pick::SyncFolder) } else { Action::StopSync }),
                ]);
                ("設定", rows)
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
        rows.extend(self.command_rows());
        rows.extend(self.chrome_menu(m).into_iter().map(|(title, action)| row(Icon::Puzzle, &title, "", action)));
        rows
    }

    fn panel(&mut self, c: &mut Canvas, w: f32, h: f32, menu: Rect) {
        let t = self.open.value;
        let shown = self.panel.unwrap_or(self.shown_panel);
        let context = self.context.is_some();
        let (title, rows) = if context { ("", self.context_rows()) } else { self.panel_rows(shown) };
        let head = if title.is_empty() { 8.0 } else { 48.0 };
        let content = rows.len().max(1) as f32 * ROW;
        let width = if context { 270.0 } else if shown == Panel::Ai { 430.0 } else { 350.0f32 }.min(w - 28.0);
        let height = (head + content + 8.0).min(h - HEADER - 20.0).max(100.0);
        let to = match &self.context {
            Some(m) => Rect::new(m.at.0.min(w - width - 10.0).max(10.0), m.at.1.min(h - height - 10.0).max(10.0), width, height),
            None => Rect::new(w - width - 10.0, menu.y + menu.h + 8.0, width, height),
        };
        let from = match &self.context {
            Some(m) => Rect::new(m.at.0, m.at.1, 20.0, 20.0),
            None => menu,
        };
        // The middle runs ahead of the size, as if the glass were thrown there.
        let size = from.lerp(&to, t);
        let (a, b, ahead) = (from.center(), to.center(), if t < 1.0 { t.max(0.0).powf(0.57) } else { t });
        let r = Rect::new(lerp(a.0, b.0, ahead) - size.w / 2.0, lerp(a.1, b.1, ahead) - size.h / 2.0, size.w, size.h);
        let radius = self.tokens.panel_radius;
        c.erase(r, radius);
        self.put(r, radius, Part::Panel, (t * 3.0).clamp(0.0, 1.0));
        self.hits.push((r, Action::Absorb));
        // Contents appear once the panel has nearly reached its size.
        let alpha = ((t - 0.55) / 0.4).clamp(0.0, 1.0);
        if alpha <= 0.0 {
            return;
        }
        if !title.is_empty() {
            let back = Rect::new(r.x + 8.0, r.y + 7.0, 36.0, 36.0);
            self.icon_button(c, back, Icon::Back, Action::ShowPanel(Panel::Main), true);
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

    fn toast(&mut self, c: &mut Canvas, w: f32, h: f32) {
        let Some((text, _)) = self.notice.clone() else { self.arrived[2] = None; return };
        let tw = c.measure(&text, TEXT).min(w - 100.0);
        let r = Rect::new((w - tw) / 2.0 - 24.0, h - 76.0, tw + 48.0, 46.0);
        self.arrive(c, 2, "", r, 23.0);
        c.text(&text, Rect::new(r.x + 24.0, r.y, tw + 4.0, r.h), TEXT, false, 1.0);
        c.fade = 1.0;
        self.hits.push((r, Action::Absorb));
    }

    fn dialog(&mut self, c: &mut Canvas, w: f32, h: f32) {
        let Some(i) = self.question() else { self.arrived[1] = None; return };
        let q = &self.questions[i];
        let host = display_host(&q.origin).trim_end_matches('/').to_owned();
        let login = matches!(q.ask, Ask::Login { .. });
        let (title, text, yes, no, input) = match &q.ask {
            Ask::Permission { what, .. } | Ask::Media { what, .. } =>
                (format!("{host} が許可を求めています"), format!("{what}の使用を許可しますか？"), "許可", "許可しない", false),
            Ask::Alert { text, .. } => (format!("{host} からのメッセージ"), text.clone(), "OK", "", false),
            Ask::Confirm { text, .. } => (format!("{host} からの確認"), text.clone(), "OK", "キャンセル", false),
            Ask::Prompt { text, .. } => (format!("{host} への入力"), text.clone(), "OK", "キャンセル", true),
            Ask::Leave { .. } => ("このページを離れますか？".into(), "入力した内容は失われる可能性があります".into(),
                                  "離れる", "とどまる", false),
            Ask::Login { host, .. } => ("ログインが必要です".into(), format!("{host}\n1段目にユーザー名、2段目にパスワードを入力してください"),
                                        "ログイン", "キャンセル", true),
            Ask::SaveLogin(p) => ("ログインを保存しますか？".into(), format!("{}\n{}", display_host(&p.url), p.user), "保存", "今はしない", false),
            Ask::FillLogin(p) => ("保存したログインを入力しますか？".into(), format!("{}\n{}", display_host(&p.url), p.user), "入力", "閉じる", false),
            Ask::Install(e) => {
                let old = if self.extensions.get(&e.id).is_some() { "を更新しますか？" } else { "を追加しますか？" };
                (format!("「{}」{old}", e.name), format!("{}\n\nできること:\n{}", e.description, listed(&e.grants())),
                 "許可して追加", "キャンセル", false)
            }
            Ask::Chrome(o) => (format!("Chrome拡張機能「{}」を追加しますか？", o.name), format!("できること:\n{}", listed(&o.grants)),
                               "追加", "キャンセル", false),
            Ask::Free => ("確認なしで全部まかせますか？".into(), "AIは、あなたのログイン状態で、すべてのタブと設定を、確認なしで操作します。購入・送信・削除も、保存したログインやカードの入力もできます（値はAIに見せません）。悪意のあるページがAIをだますと、それも確認なしで行われます。いつでもここで戻せます".into(),
                          "まかせる", "キャンセル", false),
            Ask::Agent { title, text, .. } => (title.clone(), text.clone(), "許可", "許可しない", false),
            Ask::Input(kind) => {
                let (title, text, yes) = match kind {
                    Input::Wish => ("AIに頼む", "してほしいことを書いてください。ログイン済みのサイトを使うときや、購入・送信などの前には確認が出ます", "頼む"),
                    Input::Key => ("Anthropic APIキー", "console.anthropic.com で作ったキーを入れてください。料金はAnthropicから請求されます。キーはこの端末の鍵保管庫に保存します", "保存"),
                    Input::Card => ("AIが入力できるカード", "番号 月/年 セキュリティコード 名義 の順に、空白で区切って入れてください。空にすると消します。この端末の鍵保管庫に保存し、AIには見せません", "保存"),
                    Input::Local => ("このPCの中のAI", "Anthropic形式で話せるAIのアドレスとモデル名を、空白で区切って入れてください\n例: http://localhost:11434 モデル名", "使う"),
                    Input::Relay => ("中継のアドレス", "作った中継のアドレスを入れてください。空にすると、中継の設定と鍵を消します\n例: https://shizuku-relay.○○.workers.dev", "つなぐ"),
                    Input::Name => ("手順を保存", "名前を付けてください。入力した文字も一緒に保存されます", "保存"),
                };
                (title.into(), text.into(), yes, "キャンセル", !matches!(kind, Input::Key | Input::Card))
            }
            Ask::Show { title, text, .. } => (title.clone(), text.clone(), "閉じる", "", false),
            Ask::Enable { name, grants, .. } => (format!("「{name}」をオンにしますか？"), format!("できること:\n{}", listed(grants)),
                                                 "許可", "キャンセル", false),
        };
        let key = matches!(q.ask, Ask::Input(Input::Key | Input::Card));
        let lines = wrap(c, &text, 350.0, 12);
        let qr = if let Ask::Show { qr, .. } = &q.ask { qr.clone() } else { None };
        let height = 66.0 + lines.len() as f32 * 22.0 + if login { 102.0 } else if input || key { 54.0 } else if qr.is_some() { 312.0 } else { 0.0 } + 62.0;
        let r = Rect::new((w - 430.0) / 2.0, (h - height) * 0.4, 430.0, height);
        // Nothing behind the dialog can be clicked while it waits.
        self.hits.push((Rect::new(0.0, TABS, w, h), Action::Absorb));
        let radius = self.tokens.panel_radius;
        self.arrive(c, 1, &title, r, radius);
        c.text(&title, Rect::new(r.x + 26.0, r.y + 18.0, 378.0, 30.0), 16.0, true, 1.0);
        for (n, line) in lines.iter().enumerate() {
            c.text(line, Rect::new(r.x + 26.0, r.y + 54.0 + n as f32 * 22.0, 382.0, 22.0), TEXT, false, 0.85);
        }
        if let Some(qr) = &qr {
            c.qr(qr, Rect::new(r.x + (r.w - 300.0) / 2.0, r.y + 62.0 + lines.len() as f32 * 22.0, 300.0, 300.0), 1.0);
        }
        if input || key {
            let area = Rect::new(r.x + 26.0, r.y + 64.0 + lines.len() as f32 * 22.0, 378.0, 38.0);
            c.round_rect(area, 12.0, Tone::Highlight, 1.0);
            self.draw_field(c, Rect::new(area.x + 14.0, area.y, area.w - 28.0, area.h), if key { Focus::Secret } else { Focus::Dialog }, if login { "ユーザー名" } else { "" });
            if login {
                let area = Rect::new(area.x, area.y + 48.0, area.w, area.h);
                c.round_rect(area, 12.0, Tone::Highlight, 1.0);
                self.draw_field(c, Rect::new(area.x + 14.0, area.y, area.w - 28.0, area.h), Focus::Secret, "パスワード");
            }
        }
        let y = r.y + r.h - 56.0;
        self.button(c, Rect::new(r.x + r.w - 146.0, y, 120.0, 38.0), yes, Action::Answer(true), true);
        if !no.is_empty() {
            self.button(c, Rect::new(r.x + r.w - 278.0, y, 120.0, 38.0), no, Action::Answer(false), false);
        }
        c.fade = 1.0;
    }
}

fn listed(grants: &[String]) -> String {
    if grants.is_empty() { "・特になし".into() } else { grants.iter().map(|g| format!("・{g}")).collect::<Vec<_>>().join("\n") }
}

fn keys_shown(s: &str) -> String {
    if cfg!(target_os = "macos") { s.replace("Ctrl+", "⌘").replace("Shift+", "⇧") } else { s.to_owned() }
}
