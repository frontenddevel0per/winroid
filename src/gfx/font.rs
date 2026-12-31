//! Шрифты: файлы, семейства с запасными, подбор начертания. Метрики берём из таблиц шрифта сами: на Mac и Windows
//! системные движки округляют их по-своему, а вёрстка Android рассчитана на одни и те же.
use rustybuzz::{ttf_parser, Face as Buzz};
use skia_safe::{font_arguments::{variation_position::Coordinate, VariationPosition}, Data, FontArguments, FontMgr, Typeface};
use std::{collections::HashMap, sync::{Arc, Mutex, OnceLock}};

pub struct FontFile { pub data: &'static [u8], pub index: u32, pub weight: i32, pub italic: bool, axes: Vec<(u32, f32)>, tf: OnceLock<Option<Typeface>>, buzz: OnceLock<Option<Buzz<'static>>> }
// Typeface со счётчиком ссылок из атомиков, Buzz после создания только читается
unsafe impl Send for FontFile {}
unsafe impl Sync for FontFile {}
#[derive(Clone, Copy, Default, Debug)]
pub struct Metrics { pub ascent: f32, pub descent: f32, pub leading: f32, pub top: f32, pub bottom: f32, pub underline: f32, pub underline_w: f32, pub strike: f32, pub strike_w: f32 }
impl FontFile {
    pub fn new(data: &'static [u8], index: u32, weight: i32, italic: i32, axes: Vec<(u32, f32)>) -> Option<FontFile> {
        let f = ttf_parser::Face::parse(data, index).ok()?;
        Some(FontFile { data, index, weight: if weight < 0 { f.weight().to_number() as i32 } else { weight }, italic: if italic < 0 { f.is_italic() } else { italic != 0 }, axes, tf: OnceLock::new(), buzz: OnceLock::new() })
    }
    pub fn typeface(&self) -> Option<Typeface> {
        self.tf.get_or_init(|| {
            // байты живут вечно: шрифт отображён из файла
            let t = FontMgr::default().new_from_data(unsafe { Data::new_bytes(self.data) }, self.index)?;
            if self.axes.is_empty() { return Some(t); }
            let c: Vec<_> = self.axes.iter().map(|&(a, v)| Coordinate { axis: a.into(), value: v }).collect();
            let v = t.clone_with_arguments(&FontArguments::new().set_variation_design_position(VariationPosition { coordinates: &c })).or(Some(t.clone()));
            v
        }).clone()
    }
    pub fn buzz(&self) -> Option<&Buzz<'static>> {
        self.buzz.get_or_init(|| { let mut f = Buzz::from_slice(self.data, self.index)?; for &(a, v) in &self.axes { f.set_variation(ttf_parser::Tag(a), v); } Some(f) }).as_ref()
    }
    pub fn has(&self, c: char) -> bool { self.buzz().is_some_and(|b| b.glyph_index(c).is_some()) }
    /// Для размера 1.
    pub fn metrics(&self) -> Metrics {
        let Some(f) = self.buzz() else { return Metrics::default() };
        let u = f.units_per_em() as f32;
        let b = f.global_bounding_box();
        let (un, st) = (f.underline_metrics(), f.strikeout_metrics());
        Metrics { ascent: -f.ascender() as f32 / u, descent: -f.descender() as f32 / u, leading: f.line_gap() as f32 / u, top: -b.y_max as f32 / u, bottom: -b.y_min as f32 / u, underline: un.map_or(0.11, |m| -m.position as f32 / u), underline_w: un.map_or(0.05, |m| m.thickness as f32 / u), strike: st.map_or(-0.26, |m| -m.position as f32 / u), strike_w: st.map_or(0.05, |m| m.thickness as f32 / u) }
    }
}
pub struct Family { pub fonts: Vec<Arc<FontFile>>, pub langs: String, pub variant: i32 }
impl Family {
    fn best(&self, weight: i32, italic: bool) -> Option<&Arc<FontFile>> { self.fonts.iter().min_by_key(|f| (f.weight - weight).abs() / 100 + if f.italic != italic { 2 } else { 0 }) }
    pub fn emoji(&self) -> bool { self.langs.contains("Zsye") }
}
/// Набор семейств: первое — своё, остальные запасные.
pub struct Set { pub families: Vec<Arc<Family>>, cache: Mutex<HashMap<char, u16>> }
impl Set {
    pub fn new(families: Vec<Arc<Family>>) -> Arc<Set> { Arc::new(Set { families, cache: Mutex::default() }) }
    fn pick(&self, c: char) -> usize {
        if let Some(&i) = self.cache.lock().unwrap().get(&c) { return i as usize; }
        let has = |f: &Arc<Family>| f.fonts.first().is_some_and(|x| x.has(c));
        let mut i = self.families.iter().position(has).unwrap_or(0);
        // эмодзи — из цветного шрифта, если он есть
        if i != 0 && (0x1f000..0x20000).contains(&(c as u32)) { if let Some(e) = self.families.iter().position(|f| f.emoji() && has(f)) { i = e; } }
        self.cache.lock().unwrap().insert(c, i as u16);
        i
    }
}
/// android.graphics.Typeface.
#[derive(Clone)]
pub struct Face { pub set: Arc<Set>, pub weight: i32, pub italic: bool, pub base: i32 }
#[derive(Clone)]
pub struct Pick { pub font: Arc<FontFile>, pub bold: bool, pub skew: bool }
impl Face {
    pub fn style(&self) -> i32 { (self.weight >= 600) as i32 | (self.italic as i32) << 1 }
    pub fn pick(&self, c: char) -> Option<Pick> { self.from(self.set.pick(c)) }
    pub fn primary(&self) -> Option<Pick> { self.from(0) }
    fn from(&self, i: usize) -> Option<Pick> {
        let f = self.set.families.get(i)?.best(self.weight, self.italic)?;
        Some(Pick { bold: self.weight >= 600 && self.weight - f.weight >= 200, skew: self.italic && !f.italic, font: f.clone() })
    }
    pub fn metrics(&self) -> Metrics { self.primary().map_or(Metrics::default(), |p| p.font.metrics()) }
}
static DEFAULT: Mutex<Option<Face>> = Mutex::new(None);
pub fn set_default(f: Face) { *DEFAULT.lock().unwrap() = Some(f); }
pub fn default_face() -> Option<Face> { DEFAULT.lock().unwrap().clone() }
