//! Text and icons, drawn on the CPU. Red is ink, green the accent colour and
//! blue a soft highlight; the glass shader turns them into real colours.
use cosmic_text::{Attrs, Buffer, Family, FontSystem, Metrics, Shaping, SwashCache, SwashContent, Weight, Wrap};
use std::collections::HashMap;
use tiny_skia::{BlendMode, Color, FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, Stroke, Transform};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }
    pub fn contains(&self, p: (f32, f32)) -> bool {
        p.0 >= self.x && p.0 < self.x + self.w && p.1 >= self.y && p.1 < self.y + self.h
    }
    pub fn center(&self) -> (f32, f32) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }
    pub fn inset(&self, d: f32) -> Self {
        Self::new(self.x + d, self.y + d, (self.w - 2.0 * d).max(0.0), (self.h - 2.0 * d).max(0.0))
    }
    pub fn lerp(&self, to: &Rect, t: f32) -> Self {
        let l = |a: f32, b: f32| a + (b - a) * t;
        Self::new(l(self.x, to.x), l(self.y, to.y), l(self.w, to.w).max(1.0), l(self.h, to.h).max(1.0))
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Tone {
    Ink,
    Accent,
    Highlight,
    /// White and black whatever is behind, for pictures that cameras read.
    Paper,
    Print,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Icon {
    Back, Forward, Reload, Stop, Plus, Close, More, Star, StarFilled, Search, Private,
    Download, Up, Down, Clock, Check, Gear, Undo, Trash, Lock, Open, Puzzle, Folder, Brush, Sync,
}

#[derive(Clone)]
pub struct Qr {
    side: usize,
    dark: Vec<bool>,
}

impl Qr {
    pub fn new(text: &str) -> Result<Self, String> {
        let code = qrcode::QrCode::with_error_correction_level(text, qrcode::EcLevel::L).map_err(|e| e.to_string())?;
        Ok(Self { side: code.width(), dark: code.to_colors().into_iter().map(|c| c == qrcode::Color::Dark).collect() })
    }
}

pub struct Canvas {
    pixmap: Pixmap,
    pub scale: f32,
    /// Text and icons drawn while set suit the accent colour, for use on top of the accent colour.
    pub on_accent: bool,
    /// How visible everything drawn from now on is.
    pub fade: f32,
    clear: bool,
    fonts: FontSystem,
    glyphs: SwashCache,
    shaped: HashMap<(String, u32, bool), Buffer>,
}

impl Canvas {
    pub fn new() -> Self {
        Self {
            pixmap: Pixmap::new(1, 1).unwrap(),
            scale: 1.0,
            on_accent: false,
            fade: 1.0,
            clear: false,
            fonts: FontSystem::new(),
            glyphs: SwashCache::new(),
            shaped: HashMap::new(),
        }
    }

    pub fn begin(&mut self, width: u32, height: u32, scale: f32) {
        if self.pixmap.width() != width || self.pixmap.height() != height {
            self.pixmap = Pixmap::new(width.max(1), height.max(1)).unwrap();
        } else {
            self.pixmap.fill(Color::TRANSPARENT);
        }
        if self.shaped.len() > 400 {
            self.shaped.clear();
        }
        self.scale = scale;
    }

    pub fn data(&self) -> &[u8] {
        self.pixmap.data()
    }

    fn paint(tone: Tone, alpha: f32) -> Paint<'static> {
        let a = alpha.clamp(0.0, 1.0);
        let (r, g, b) = match tone {
            Tone::Ink => (1.0, 0.0, 0.0),
            Tone::Accent => (0.0, 1.0, 0.0),
            Tone::Highlight => (0.0, 0.0, 1.0),
            Tone::Paper => (1.0, 1.0, 1.0),
            Tone::Print => (1.0, 0.0, 1.0),
        };
        let mut paint = Paint::default();
        paint.set_color(Color::from_rgba(r, g, b, a).unwrap());
        paint.anti_alias = true;
        paint
    }

    pub fn round_rect(&mut self, r: Rect, radius: f32, tone: Tone, alpha: f32) {
        let q = radius.min(r.w / 2.0).min(r.h / 2.0).max(0.0);
        let k = q * 0.5523;
        let (x0, y0, x1, y1) = (r.x, r.y, r.x + r.w, r.y + r.h);
        let mut p = PathBuilder::new();
        p.move_to(x0 + q, y0);
        p.line_to(x1 - q, y0);
        p.cubic_to(x1 - q + k, y0, x1, y0 + q - k, x1, y0 + q);
        p.line_to(x1, y1 - q);
        p.cubic_to(x1, y1 - q + k, x1 - q + k, y1, x1 - q, y1);
        p.line_to(x0 + q, y1);
        p.cubic_to(x0 + q - k, y1, x0, y1 - q + k, x0, y1 - q);
        p.line_to(x0, y0 + q);
        p.cubic_to(x0, y0 + q - k, x0 + q - k, y0, x0 + q, y0);
        p.close();
        if let Some(path) = p.finish() {
            let t = Transform::from_scale(self.scale, self.scale);
            let mut paint = Self::paint(tone, if self.clear { alpha } else { alpha * self.fade });
            if self.clear {
                paint.blend_mode = BlendMode::DestinationOut;
            }
            self.pixmap.fill_path(&path, &paint, FillRule::Winding, t, None);
        }
    }

    /// A QR code on white paper, with pixels as sharp as the screen's.
    pub fn qr(&mut self, code: &Qr, area: Rect, alpha: f32) {
        self.round_rect(area, 14.0, Tone::Paper, alpha);
        let edge = code.side + 8;
        let dot = (area.w * self.scale / edge as f32).floor().max(1.0) / self.scale;
        let snap = |v: f32| (v * self.scale).round() / self.scale;
        let (x, y) = (snap(area.x + (area.w - dot * code.side as f32) / 2.0), snap(area.y + (area.h - dot * code.side as f32) / 2.0));
        for (i, _) in code.dark.iter().enumerate().filter(|d| *d.1) {
            self.round_rect(Rect::new(x + (i % code.side) as f32 * dot, y + (i / code.side) as f32 * dot, dot, dot), 0.0, Tone::Print, alpha);
        }
    }

    /// Clears what was drawn so far, for a panel that lies on top.
    pub fn erase(&mut self, r: Rect, radius: f32) {
        self.clear = true;
        self.round_rect(r, radius, Tone::Ink, 1.0);
        self.clear = false;
    }

    /// A round shape with soft lobes, like a biscuit.
    pub fn cookie(&mut self, c: (f32, f32), radius: f32, lobes: f32, tone: Tone, alpha: f32) {
        let mut p = PathBuilder::new();
        for i in 0..96 {
            let a = std::f32::consts::TAU * i as f32 / 96.0;
            let r = radius * (0.92 + 0.08 * (lobes * a).cos());
            let q = (c.0 + r * a.sin(), c.1 - r * a.cos());
            if i == 0 { p.move_to(q.0, q.1) } else { p.line_to(q.0, q.1) }
        }
        p.close();
        if let Some(path) = p.finish() {
            let t = Transform::from_scale(self.scale, self.scale);
            self.pixmap.fill_path(&path, &Self::paint(tone, alpha), FillRule::Winding, t, None);
        }
    }

    pub fn wave(&mut self, from: f32, to: f32, y: f32, phase: f32, tone: Tone) {
        let mut p = PathBuilder::new();
        let mut x = from;
        p.move_to(x, y + 2.0 * (x * 0.2 + phase).sin());
        while x < to {
            x = (x + 2.0).min(to);
            p.line_to(x, y + 2.0 * (x * 0.2 + phase).sin());
        }
        if let Some(path) = p.finish() {
            let stroke = Stroke { width: 3.0, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Default::default() };
            let t = Transform::from_scale(self.scale, self.scale);
            self.pixmap.stroke_path(&path, &Self::paint(tone, 1.0), &stroke, t, None);
        }
    }

    fn shape(&mut self, text: &str, size: f32, bold: bool) -> (String, u32, bool) {
        let key = (text.to_owned(), (size * self.scale * 64.0) as u32, bold);
        if !self.shaped.contains_key(&key) {
            let px = size * self.scale;
            let mut buffer = Buffer::new(&mut self.fonts, Metrics::new(px, px * 1.3));
            buffer.set_wrap(Wrap::None);
            buffer.set_size(None, None);
            let weight = if bold { Weight::SEMIBOLD } else { Weight::NORMAL };
            let attrs = Attrs::new().family(Family::SansSerif).weight(weight);
            // One line only: page titles may contain anything.
            let line: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
            buffer.set_text(&line, &attrs, Shaping::Advanced, None);
            buffer.shape_until_scroll(&mut self.fonts, false);
            self.shaped.insert(key.clone(), buffer);
        }
        key
    }

    pub fn measure(&mut self, text: &str, size: f32) -> f32 {
        if text.is_empty() {
            return 0.0;
        }
        let key = self.shape(text, size, false);
        let width = self.shaped[&key].layout_runs().map(|r| r.line_w).fold(0.0, f32::max);
        width / self.scale
    }

    /// Draws one line, vertically centred in `area`; long text fades out at the right edge.
    pub fn text(&mut self, text: &str, area: Rect, size: f32, bold: bool, alpha: f32) {
        self.text_at(text, area, 0.0, size, bold, alpha);
    }

    pub fn text_at(&mut self, text: &str, area: Rect, scroll: f32, size: f32, bold: bool, alpha: f32) {
        let alpha = alpha * self.fade;
        if text.is_empty() || area.w <= 1.0 || alpha <= 0.0 {
            return;
        }
        let key = self.shape(text, size, bold);
        let buffer = &self.shaped[&key];
        let s = self.scale;
        let (left, right) = (area.x * s, (area.x + area.w) * s);
        let origin = left - scroll * s;
        let top = (area.y + area.h / 2.0) * s - size * s * 1.3 / 2.0;
        let (pw, ph) = (self.pixmap.width() as i32, self.pixmap.height() as i32);
        let fades = buffer.layout_runs().any(|r| r.line_w - scroll * s > right - left + 1.0);
        let fade = if fades { 18.0 * s } else { 0.01 };
        let green = self.on_accent as u8 as f32;
        let pixels = self.pixmap.pixels_mut();
        for run in buffer.layout_runs() {
            for glyph in run.glyphs {
                let g = glyph.physical((origin, top + run.line_y), 1.0);
                let Some(image) = self.glyphs.get_image(&mut self.fonts, g.cache_key) else { continue };
                let step = if image.content == SwashContent::Color { 4 } else { 1 };
                let (w, h) = (image.placement.width as i32, image.placement.height as i32);
                for row in 0..h {
                    for col in 0..w {
                        let x = g.x + image.placement.left + col;
                        let y = g.y - image.placement.top + row;
                        if x < 0 || y < 0 || x >= pw || y >= ph || (x as f32) < left || x as f32 >= right {
                            continue;
                        }
                        let i = (row * w + col) as usize * step + step - 1;
                        let edge = ((right - x as f32) / fade).clamp(0.0, 1.0);
                        let a = image.data[i] as f32 / 255.0 * alpha * edge;
                        if a <= 0.0 {
                            continue;
                        }
                        let dst = &mut pixels[(y * pw + x) as usize];
                        let mix = |c: u8, to: f32| (c as f32 * (1.0 - a) + to * a * 255.0).round() as u8;
                        let (r, gr, b, al) =
                            (mix(dst.red(), 1.0), mix(dst.green(), green), mix(dst.blue(), 0.0), mix(dst.alpha(), 1.0));
                        let al = al.max(r).max(gr).max(b);
                        *dst = tiny_skia::PremultipliedColorU8::from_rgba(r, gr, b, al).unwrap();
                    }
                }
            }
        }
    }

    /// Icons are strokes on a 24-unit grid, centred at `c`.
    pub fn icon(&mut self, icon: Icon, c: (f32, f32), size: f32, tone: Tone, alpha: f32) {
        let alpha = alpha * self.fade;
        let mut p = PathBuilder::new();
        let line = |p: &mut PathBuilder, pts: &[(f32, f32)]| {
            p.move_to(pts[0].0, pts[0].1);
            pts[1..].iter().for_each(|q| p.line_to(q.0, q.1));
        };
        let mut fill = false;
        match icon {
            Icon::Back => line(&mut p, &[(14.5, 5.5), (8.0, 12.0), (14.5, 18.5)]),
            Icon::Forward => line(&mut p, &[(9.5, 5.5), (16.0, 12.0), (9.5, 18.5)]),
            Icon::Up => line(&mut p, &[(5.5, 15.0), (12.0, 8.5), (18.5, 15.0)]),
            Icon::Down => line(&mut p, &[(5.5, 9.0), (12.0, 15.5), (18.5, 9.0)]),
            Icon::Check => line(&mut p, &[(5.0, 12.5), (10.0, 17.5), (19.0, 7.0)]),
            Icon::Plus => {
                line(&mut p, &[(12.0, 5.0), (12.0, 19.0)]);
                line(&mut p, &[(5.0, 12.0), (19.0, 12.0)]);
            }
            Icon::Close | Icon::Stop => {
                line(&mut p, &[(6.5, 6.5), (17.5, 17.5)]);
                line(&mut p, &[(17.5, 6.5), (6.5, 17.5)]);
            }
            Icon::More => {
                fill = true;
                [5.5, 12.0, 18.5].iter().for_each(|y| p.push_circle(12.0, *y, 1.8));
            }
            Icon::Star | Icon::StarFilled => {
                fill = icon == Icon::StarFilled;
                for i in 0..10 {
                    let a = std::f32::consts::PI * (i as f32 / 5.0 - 0.5);
                    let r = if i % 2 == 0 { 8.5 } else { 3.9 };
                    let q = (12.0 + r * a.cos(), 12.6 + r * a.sin());
                    if i == 0 { p.move_to(q.0, q.1) } else { p.line_to(q.0, q.1) }
                }
                p.close();
            }
            Icon::Search => {
                p.push_circle(10.5, 10.5, 5.5);
                line(&mut p, &[(14.8, 14.8), (19.5, 19.5)]);
            }
            Icon::Reload | Icon::Undo => {
                let flip = |x: f32| if icon == Icon::Undo { 24.0 - x } else { x };
                for i in 0..=20 {
                    let a = -0.6 + 5.0 * i as f32 / 20.0;
                    let q = (flip(12.0 + 7.0 * a.cos()), 12.0 + 7.0 * a.sin());
                    if i == 0 { p.move_to(q.0, q.1) } else { p.line_to(q.0, q.1) }
                }
                line(&mut p, &[(flip(18.6), 3.6), (flip(18.0), 8.4), (flip(13.2), 7.8)]);
            }
            Icon::Private => {
                p.push_circle(7.5, 14.5, 3.5);
                p.push_circle(16.5, 14.5, 3.5);
                line(&mut p, &[(11.0, 14.0), (13.0, 14.0)]);
                line(&mut p, &[(3.5, 8.5), (20.5, 8.5)]);
                line(&mut p, &[(7.0, 8.5), (8.5, 4.5), (15.5, 4.5), (17.0, 8.5)]);
            }
            Icon::Download => {
                line(&mut p, &[(12.0, 4.5), (12.0, 15.0)]);
                line(&mut p, &[(7.5, 11.0), (12.0, 15.5), (16.5, 11.0)]);
                line(&mut p, &[(5.5, 19.5), (18.5, 19.5)]);
            }
            Icon::Clock => {
                p.push_circle(12.0, 12.0, 8.0);
                line(&mut p, &[(12.0, 7.5), (12.0, 12.0), (15.0, 14.0)]);
            }
            Icon::Gear => {
                for (y, x) in [(7.0, 15.5), (12.0, 8.5), (17.0, 13.5)] {
                    line(&mut p, &[(4.5, y), (x - 2.0, y)]);
                    line(&mut p, &[(x + 2.0, y), (19.5, y)]);
                    p.push_circle(x, y, 2.0);
                }
            }
            Icon::Trash => {
                line(&mut p, &[(5.0, 7.0), (19.0, 7.0)]);
                line(&mut p, &[(9.5, 7.0), (10.0, 4.5), (14.0, 4.5), (14.5, 7.0)]);
                line(&mut p, &[(6.8, 7.0), (7.8, 19.5), (16.2, 19.5), (17.2, 7.0)]);
            }
            Icon::Lock => {
                line(&mut p, &[(6.5, 11.0), (17.5, 11.0), (17.5, 19.0), (6.5, 19.0), (6.5, 11.0)]);
                line(&mut p, &[(8.7, 11.0), (8.7, 8.0), (10.0, 5.6), (12.0, 5.0), (14.0, 5.6), (15.3, 8.0), (15.3, 11.0)]);
            }
            Icon::Puzzle => {
                line(&mut p, &[(5.0, 8.0), (9.5, 8.0)]);
                p.cubic_to(7.5, 3.0, 15.0, 3.0, 13.0, 8.0);
                line(&mut p, &[(13.0, 8.0), (17.0, 8.0), (17.0, 12.0)]);
                p.cubic_to(21.5, 10.0, 21.5, 17.5, 17.0, 15.5);
                line(&mut p, &[(17.0, 15.5), (17.0, 19.5), (5.0, 19.5), (5.0, 8.0)]);
            }
            Icon::Folder => line(&mut p, &[
                (4.5, 18.5), (4.5, 6.0), (9.5, 6.0), (11.5, 8.5), (19.5, 8.5), (19.5, 18.5), (4.5, 18.5),
            ]),
            Icon::Brush => {
                line(&mut p, &[(19.0, 5.0), (11.0, 13.0)]);
                p.push_circle(8.0, 16.0, 3.5);
            }
            Icon::Sync => {
                line(&mut p, &[(5.0, 9.0), (18.5, 9.0), (15.0, 5.5)]);
                line(&mut p, &[(19.0, 15.0), (5.5, 15.0), (9.0, 18.5)]);
            }
            Icon::Open => {
                line(&mut p, &[(13.5, 5.0), (19.0, 5.0), (19.0, 10.5)]);
                line(&mut p, &[(19.0, 5.0), (11.5, 12.5)]);
                line(&mut p, &[(10.0, 6.5), (5.0, 6.5), (5.0, 19.0), (17.5, 19.0), (17.5, 14.0)]);
            }
        }
        let Some(path) = p.finish() else { return };
        let k = self.scale * size / 24.0;
        let t = Transform::from_row(k, 0.0, 0.0, k, (c.0 - size / 2.0) * self.scale, (c.1 - size / 2.0) * self.scale);
        let mut paint = Self::paint(tone, alpha);
        if self.on_accent {
            paint.set_color(Color::from_rgba(1.0, 1.0, 0.0, alpha.clamp(0.0, 1.0)).unwrap());
        }
        if fill {
            self.pixmap.fill_path(&path, &paint, FillRule::Winding, t, None);
        } else {
            let stroke = Stroke {
                width: 1.9,
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                ..Default::default()
            };
            self.pixmap.stroke_path(&path, &paint, &stroke, t, None);
        }
    }
}
