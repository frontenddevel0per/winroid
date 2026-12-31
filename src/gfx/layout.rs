//! Строка → глифы с местами; ширины по буквам; переносы.
use super::font::*;
use rustybuzz::{ttf_parser::Tag, Direction, Feature, UnicodeBuffer};
use skia_safe::{font::Edging, paint, Color, Font, FontHinting, Paint, Path, Point, Rect};
use std::{collections::HashMap, sync::{Arc, Mutex}};

pub const ANTI: i32 = 1;
pub const FILTER: i32 = 2;
pub const UNDERLINE: i32 = 8;
pub const STRIKE: i32 = 0x10;
pub const FAKE_BOLD: i32 = 0x20;

/// android.graphics.Paint.
#[derive(Clone)]
pub struct Pt { pub p: Paint, pub flags: i32, pub face: Option<Face>, pub size: f32, pub scale: f32, pub skew: f32, pub letter: f32, pub word: f32, pub align: i32, pub hinting: i32, pub hyphen: (i32, i32), pub features: String, pub shadow: Option<(f32, f32, f32, Color)>, pub elegant: bool }
impl Default for Pt {
    fn default() -> Pt { let mut p = Paint::default(); p.set_color(Color::BLACK); Pt { p, flags: 0, face: None, size: 12., scale: 1., skew: 0., letter: 0., word: 0., align: 0, hinting: 1, hyphen: (0, 0), features: String::new(), shadow: None, elegant: false } }
}
unsafe impl Send for Pt {}
impl Pt {
    pub fn face(&self) -> Option<Face> { self.face.clone().or_else(default_face) }
    pub fn filter(&self) -> bool { self.flags & FILTER != 0 }
    pub fn metrics(&self) -> Metrics {
        let (m, s) = (self.face().map_or(Metrics::default(), |f| f.metrics()), self.size);
        Metrics { ascent: m.ascent * s, descent: m.descent * s, leading: m.leading * s, top: m.top * s, bottom: m.bottom * s, underline: m.underline * s, underline_w: m.underline_w * s, strike: m.strike * s, strike_w: m.strike_w * s }
    }
    fn font(&self, k: &Pick) -> Option<Font> {
        let mut f = Font::new(k.font.typeface()?, self.size);
        f.set_edging(if self.flags & ANTI != 0 { Edging::AntiAlias } else { Edging::Alias }).set_hinting(FontHinting::None).set_subpixel(true).set_linear_metrics(true).set_baseline_snap(false).set_scale_x(self.scale).set_skew_x(self.skew - if k.skew { 0.25 } else { 0. });
        f.set_embolden(k.bold || self.flags & FAKE_BOLD != 0);
        Some(f)
    }
}
pub struct Run { pub font: Font, pub glyphs: Vec<u16>, pub at: Vec<Point>, pub ascent: f32, pub descent: f32 }
/// Готовая строка: места глифов от начала строки, ширина каждой единицы UTF-16.
#[derive(Default)]
pub struct Shaped { pub runs: Vec<Run>, pub adv: Vec<f32>, pub width: f32 }
unsafe impl Send for Shaped {}
unsafe impl Sync for Shaped {}

#[derive(Hash, PartialEq, Eq)]
struct Key { text: Vec<u16>, set: usize, weight: i32, italic: bool, size: u32, scale: u32, skew: u32, letter: u32, word: u32, flags: i32, rtl: bool, features: String }

pub fn shape(text: &[u16], rtl: bool, p: &Pt) -> Arc<Shaped> {
    static CACHE: Mutex<Option<HashMap<Key, Arc<Shaped>>>> = Mutex::new(None);
    let Some(face) = p.face() else { return Arc::new(Shaped { adv: vec![0.; text.len()], ..Default::default() }) };
    let k = Key { text: text.to_vec(), set: Arc::as_ptr(&face.set) as usize, weight: face.weight, italic: face.italic, size: p.size.to_bits(), scale: p.scale.to_bits(), skew: p.skew.to_bits(), letter: p.letter.to_bits(), word: p.word.to_bits(), flags: p.flags & (ANTI | FAKE_BOLD), rtl, features: p.features.clone() };
    if let Some(s) = CACHE.lock().unwrap().get_or_insert_with(HashMap::new).get(&k) { return s.clone(); }
    let s = Arc::new(shape_now(text, rtl, p, &face));
    let mut g = CACHE.lock().unwrap();
    let m = g.as_mut().unwrap();
    if m.len() > 4000 { m.clear(); }
    m.insert(k, s.clone());
    s
}
fn stick(c: char) -> bool { matches!(c as u32, 0x200c | 0x200d | 0xfe00..=0xfe0f | 0x1f3fb..=0x1f3ff | 0x300..=0x36f | 0x20e3 | 0xe0020..=0xe007f) }
fn blank(c: char) -> bool { matches!(c, '\u{200b}' | '\u{200e}' | '\u{200f}' | '\u{2060}' | '\u{feff}' | '\u{ad}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}') || (c as u32) < 32 }
fn shape_now(text: &[u16], rtl: bool, p: &Pt, face: &Face) -> Shaped {
    let mut out = Shaped { adv: vec![0.; text.len()], ..Default::default() };
    let mut at = 0;
    let all: Vec<(usize, char)> = char::decode_utf16(text.iter().copied()).map(|r| { let (n, c) = match r { Ok(c) => (c.len_utf16(), c), Err(_) => (1, '\u{fffd}') }; at += n; (at - n, c) }).collect();
    // куски с одним шрифтом
    let mut parts: Vec<(Pick, Vec<(usize, char)>)> = vec![];
    for (i, c) in all {
        if let Some(l) = parts.last_mut() { if stick(c) || blank(c) || (c == ' ' && l.0.font.has(c)) { l.1.push((i, c)); continue; } }
        let Some(k) = face.pick(c) else { continue };
        match parts.last_mut() { Some(l) if Arc::ptr_eq(&l.0.font, &k.font) => l.1.push((i, c)), _ => parts.push((k, vec![(i, c)])) }
    }
    if rtl { parts.reverse(); }
    let mut feats: Vec<Feature> = vec![];
    if p.letter != 0. { for t in [b"liga", b"clig"] { feats.push(Feature::new(Tag::from_bytes(t), 0, ..)); } }
    for f in p.features.split(',') { if let Ok(f) = f.trim().replace(['\'', '"'], "").parse() { feats.push(f); } }
    let mut x = 0f32;
    let gap = p.letter * p.size * p.scale;
    for (k, chars) in parts {
        let (Some(b), Some(font)) = (k.font.buzz(), p.font(&k)) else { continue };
        let mut u = UnicodeBuffer::new();
        for &(i, c) in &chars { u.add(if blank(c) && c != '\u{200b}' { '\u{200b}' } else { c }, i as u32); }
        u.guess_segment_properties();
        u.set_direction(if rtl { Direction::RightToLeft } else { Direction::LeftToRight });
        let g = rustybuzz::shape(b, &feats, u);
        let s = p.size / b.units_per_em() as f32;
        let (sx, m) = (s * p.scale, k.font.metrics());
        let mut r = Run { font, glyphs: vec![], at: vec![], ascent: m.ascent * p.size, descent: m.descent * p.size };
        let mut last = u32::MAX;
        for (i, q) in g.glyph_infos().iter().zip(g.glyph_positions()) {
            let first = i.cluster != last;
            last = i.cluster;
            if first { x += gap / 2.; }
            r.glyphs.push(i.glyph_id as u16);
            r.at.push(Point::new(x + q.x_offset as f32 * sx, -q.y_offset as f32 * s));
            let mut a = q.x_advance as f32 * sx;
            if text.get(i.cluster as usize) == Some(&32) { a += p.word; }
            x += a;
            if first { x += gap / 2.; a += gap; }
            out.adv[i.cluster as usize] += a;
        }
        out.runs.push(r);
    }
    out.width = x;
    out
}
impl Shaped {
    pub fn bounds(&self) -> Rect {
        let mut all = Rect::default();
        for r in &self.runs {
            let mut b = vec![Rect::default(); r.glyphs.len()];
            r.font.get_bounds(&r.glyphs, &mut b, None);
            for (b, p) in b.iter().zip(&r.at) { if !b.is_empty() { all.join(b.with_offset(*p)); } }
        }
        all
    }
    pub fn path(&self, x: f32, y: f32, out: &mut skia_safe::PathBuilder) {
        for r in &self.runs { for (g, p) in r.glyphs.iter().zip(&r.at) { if let Some(q) = r.font.get_path(*g) { out.add_path(&q.with_offset((p.x + x, p.y + y)), None); } } }
    }
    pub fn draw(&self, c: &skia_safe::Canvas, x: f32, y: f32, p: &Paint) { for r in &self.runs { c.draw_glyphs_at(&r.glyphs, r.at.as_slice(), (x, y), &r.font, p); } }
}
/// Нарисовать строку вместе с тенью и подчёркиванием. Возвращает замыкание для холста.
pub fn drawer(s: Arc<Shaped>, x: f32, y: f32, p: &Pt) -> impl Fn(&skia_safe::Canvas) + 'static {
    let mut lines: Vec<Rect> = vec![];
    if p.flags & (UNDERLINE | STRIKE) != 0 {
        let m = p.metrics();
        if p.flags & UNDERLINE != 0 { lines.push(Rect::from_xywh(x, y + m.underline, s.width, m.underline_w.max(1.))); }
        if p.flags & STRIKE != 0 { lines.push(Rect::from_xywh(x, y + m.strike, s.width, m.strike_w.max(1.))); }
    }
    let (q, sh) = (p.p.clone(), p.shadow.map(|v| shadow_paint(&p.p, v)));
    move |c| {
        if let Some((d, sp)) = &sh { s.draw(c, x + d.x, y + d.y, sp); }
        s.draw(c, x, y, &q);
        for l in &lines { c.draw_rect(l, &q); }
    }
}
pub fn shadow_paint(p: &Paint, (r, dx, dy, col): (f32, f32, f32, Color)) -> (Point, Paint) {
    let mut q = p.clone();
    let a = if col.a() == 255 { p.alpha() } else { col.a() };
    q.set_shader(None).set_color(col.with_a(a));
    if r > 0. { q.set_mask_filter(skia_safe::MaskFilter::blur(skia_safe::BlurStyle::Normal, 0.57735 * r + 0.5, None)); }
    (Point::new(dx, dy), q)
}
pub fn text_path(t: &[u16], x: f32, y: f32, p: &Pt, rtl: bool) -> Path { let mut b = skia_safe::PathBuilder::new(); let s = shape(t, rtl, p); s.path(x - align(p, s.width), y, &mut b); b.detach() }
pub fn align(p: &Pt, w: f32) -> f32 { match p.align { 1 => w / 2., 2 => w, _ => 0. } }
pub fn is_stroke(p: &Paint) -> bool { p.style() != paint::Style::Fill }

// ---- абзац ----

pub struct Piece { pub start: usize, pub end: usize, pub p: Option<Pt>, pub rtl: bool }
/// android.graphics.text.MeasuredText.
pub struct Measured { pub adv: Vec<f32>, pub pieces: Vec<Piece>, ext: Vec<(f32, f32)> }
impl Measured {
    pub fn new(text: &[u16], pieces: Vec<(Piece, f32)>) -> Measured {
        let mut m = Measured { adv: vec![0.; text.len()], pieces: vec![], ext: vec![(0., 0.); text.len()] };
        for (c, w) in pieces {
            match &c.p {
                Some(p) => {
                    let s = shape(&text[c.start..c.end], c.rtl, p);
                    m.adv[c.start..c.end].copy_from_slice(&s.adv);
                    let (a, d) = s.runs.iter().fold((0f32, 0f32), |e, r| (e.0.min(r.ascent), e.1.max(r.descent)));
                    m.ext[c.start..c.end].fill((a, d));
                }
                None => if c.start < c.end { m.adv[c.start] = w; }
            }
            m.pieces.push(c);
        }
        m
    }
    pub fn width(&self, a: usize, b: usize) -> f32 { self.adv[a..b].iter().sum() }
    pub fn extent(&self, a: usize, b: usize) -> (f32, f32) { self.ext[a..b].iter().fold((0., 0.), |e, x| (e.0.min(x.0), e.1.max(x.1))) }
}
pub struct Line { pub end: usize, pub width: f32, pub tab: bool, pub ascent: f32, pub descent: f32 }
pub struct Limits<'a> { pub first: f32, pub count: i32, pub rest: f32, pub indents: &'a [i32], pub offset: usize, pub tabs: &'a [f32], pub tab: f32 }
impl Limits<'_> {
    fn width(&self, line: usize) -> f32 {
        let w = if (line as i32) < self.count { self.first } else { self.rest };
        w - if self.indents.is_empty() { 0. } else { self.indents[(line + self.offset).min(self.indents.len() - 1)] as f32 }
    }
    fn next_tab(&self, x: f32) -> f32 { self.tabs.iter().copied().find(|&t| t > x).unwrap_or(if self.tab > 0. { ((x / self.tab).floor() + 1.) * self.tab } else { x }) }
}
pub fn break_lines(text: &[u16], m: &Measured, l: &Limits) -> Vec<Line> {
    let n = text.len();
    let mut can = vec![false; n + 1];
    let s = String::from_utf16_lossy(text);
    let mut map: Vec<usize> = vec![0; s.len() + 1];
    let mut u = 0;
    for (b, c) in s.char_indices() { map[b] = u; u += c.len_utf16(); }
    map[s.len()] = u;
    for (b, _) in unicode_linebreak::linebreaks(&s) { can[map[b].min(n)] = true; }
    // внутри куска-замены (картинка в тексте) не рвём
    for p in &m.pieces { if p.p.is_none() { for x in &mut can[(p.start + 1).min(n)..p.end.min(n)] { *x = false; } } }
    let mut out = vec![];
    let (mut start, mut x, mut tab) = (0, 0f32, false);
    let (mut best, mut best_w, mut best_tab, mut solid) = (0, 0f32, false, 0f32);
    let mut i = 0;
    let mut push = |a: usize, b: usize, w: f32, tab: bool| { let e = m.extent(a, b); out.push(Line { end: b, width: w, tab, ascent: e.0, descent: e.1 }); };
    let mut lines = 0;
    while i < n {
        let c = text[i];
        let space = c == 32 || c == 0x2003 || c == 0x3000 || c == 10;
        let w = if c == 9 { tab = true; l.next_tab(x) - x } else { m.adv[i] };
        if !space && x + w > l.width(lines) + 0.01 && i > start && w > 0. {
            if best > start { push(start, best, best_w, best_tab); i = best; } else { push(start, i, solid, tab); }
            start = i; x = 0.; solid = 0.; tab = false; best = i; lines += 1;
            continue;
        }
        x += w;
        if !space { solid = x; }
        i += 1;
        if can[i] && i < n { best = i; best_w = solid; best_tab = tab; }
    }
    if start < n || out_empty(start, n) { push(start, n, solid, tab); }
    out
}
fn out_empty(a: usize, n: usize) -> bool { a == 0 && n == 0 }
