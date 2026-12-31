//! Ресурсы Android: таблица resources.arsc, выбор варианта под настройки экрана, стили, темы, двоичный XML.
use crate::{natives::zip::open_zip, zip::Zip};
use std::{cmp::Ordering, collections::HashMap, sync::{Arc, Mutex, OnceLock}};

fn u8_(b: &[u8], o: usize) -> u8 { b.get(o).copied().unwrap_or(0) }
fn u16_(b: &[u8], o: usize) -> u16 { b.get(o..o + 2).map_or(0, |x| u16::from_le_bytes([x[0], x[1]])) }
fn u32_(b: &[u8], o: usize) -> u32 { b.get(o..o + 4).map_or(0, |x| u32::from_le_bytes(x.try_into().unwrap())) }
/// Куски вида «тип, размер заголовка, размер»: по порядку.
fn chunks(b: &'static [u8], mut at: usize, end: usize) -> impl Iterator<Item = (u16, usize, &'static [u8])> {
    std::iter::from_fn(move || {
        if at + 8 > end.min(b.len()) { return None; }
        let n = u32_(b, at + 4) as usize;
        if n < 8 || at + n > b.len() { return None; }
        let r = (u16_(b, at), u16_(b, at + 2) as usize, &b[at..at + n]);
        at += n;
        Some(r)
    })
}

// ---- строки ----

#[derive(Clone, Copy)]
pub struct Pool { b: &'static [u8], pub count: usize, styles: usize, utf8: bool, strings: usize, style_data: usize }
impl Pool {
    pub fn new(b: &'static [u8]) -> Option<Pool> {
        if u16_(b, 0) != 1 { return None; }
        Some(Pool { b, count: u32_(b, 8) as usize, styles: u32_(b, 12) as usize, utf8: u32_(b, 16) & 0x100 != 0, strings: u32_(b, 20) as usize, style_data: u32_(b, 24) as usize })
    }
    fn offset(&self, i: usize) -> usize { u32_(self.b, u16_(self.b, 2) as usize + i * 4) as usize }
    pub fn utf16(&self, i: usize) -> Option<Vec<u16>> {
        if i >= self.count { return None; }
        let mut p = self.strings + self.offset(i);
        if self.utf8 {
            for k in 0..2 { let n = u8_(self.b, p) as usize; if k == 1 { let n = if n & 0x80 != 0 { p += 1; (n & 0x7f) << 8 | u8_(self.b, p) as usize } else { n }; return Some(crate::natives::lang::utf8_to_utf16(self.b.get(p + 1..p + 1 + n)?)); } p += if n & 0x80 != 0 { 2 } else { 1 }; }
        }
        let mut n = u16_(self.b, p) as usize;
        if n & 0x8000 != 0 { p += 2; n = (n & 0x7fff) << 16 | u16_(self.b, p) as usize; }
        Some(self.b.get(p + 2..p + 2 + n * 2)?.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect())
    }
    pub fn text(&self, i: usize) -> Option<String> { self.utf16(i).map(|s| String::from_utf16_lossy(&s)) }
    pub fn style(&self, i: usize) -> Vec<i32> {
        let mut r = vec![];
        if i >= self.styles { return r; }
        let mut p = self.style_data + self.offset(self.count + i);
        while p + 12 <= self.b.len() && u32_(self.b, p) != u32::MAX { for k in 0..3 { r.push(u32_(self.b, p + k * 4) as i32); } p += 12; }
        r
    }
    pub fn find(&self, s: &str) -> Option<usize> { (0..self.count).find(|&i| self.text(i).as_deref() == Some(s)) }
}

// ---- настройки ----

#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Config {
    pub mcc: u16, pub mnc: u16, pub lang: [u8; 2], pub country: [u8; 2], pub orientation: u8, pub touch: u8, pub density: u16, pub keyboard: u8, pub navigation: u8, pub input: u8,
    pub width: u16, pub height: u16, pub sdk: u16, pub minor: u16, pub layout: u8, pub ui: u8, pub sw: u16, pub wdp: u16, pub hdp: u16, pub script: [u8; 4], pub variant: [u8; 8], pub layout2: u8, pub color: u8,
}
impl Config {
    fn read(b: &[u8]) -> Config {
        // размер у старых таблиц меньше: чего нет, то ноль
        let n = (u32_(b, 0) as usize).min(b.len());
        let b = &b[..n];
        let a = |o: usize| u8_(b, o);
        Config {
            mcc: u16_(b, 4), mnc: u16_(b, 6), lang: [a(8), a(9)], country: [a(10), a(11)], orientation: a(12), touch: a(13), density: u16_(b, 14), keyboard: a(16), navigation: a(17), input: a(18),
            width: u16_(b, 20), height: u16_(b, 22), sdk: u16_(b, 24), minor: u16_(b, 26), layout: a(28), ui: a(29), sw: u16_(b, 30), wdp: u16_(b, 32), hdp: u16_(b, 34),
            script: [a(36), a(37), a(38), a(39)], variant: std::array::from_fn(|i| a(40 + i)), layout2: a(48), color: a(49),
        }
    }
    pub fn set_locale(&mut self, tag: &str) {
        (self.lang, self.country, self.script, self.variant) = Default::default();
        for (i, p) in tag.split(['-', '_']).enumerate() {
            let b = p.as_bytes();
            match b.len() {
                _ if i == 0 => self.lang = pack(p.to_lowercase().as_bytes(), b'a'),
                4 if b[0].is_ascii_alphabetic() => { self.script.copy_from_slice(b); self.script.make_ascii_lowercase(); self.script[0].make_ascii_uppercase(); }
                2 | 3 if self.country == [0; 2] => self.country = pack(p.to_uppercase().as_bytes(), b'0'),
                4..=8 => self.variant[..b.len()].copy_from_slice(b),
                _ => {}
            }
        }
    }
    pub fn locale(&self) -> String {
        if self.lang == [0; 2] { return String::new(); }
        let mut s = unpack(self.lang, b'a');
        if self.script != [0; 4] { s += &format!("-{}", String::from_utf8_lossy(&self.script)); }
        if self.country != [0; 2] { s += &format!("-{}", unpack(self.country, b'0')); }
        let v: String = self.variant.iter().take_while(|&&c| c != 0).map(|&c| c as char).collect();
        if !v.is_empty() { s += &format!("-{v}"); }
        s
    }
    /// Годится ли этот вариант под настройки.
    pub fn matches(&self, s: &Config) -> bool {
        let differ = |a: u16, b: u16| a != 0 && a != b;
        if differ(self.mcc, s.mcc) || differ(self.mnc, s.mnc) { return false; }
        if self.lang != [0; 2] {
            if self.lang != s.lang { return false; }
            if script(self) != script(s) { return false; }
        }
        let (dir, size, long) = (self.layout & 0xc0, self.layout & 0xf, self.layout & 0x30);
        if dir != 0 && dir != s.layout & 0xc0 || size != 0 && size > s.layout & 0xf || long != 0 && long != s.layout & 0x30 { return false; }
        if self.ui & 0xf != 0 && self.ui & 0xf != s.ui & 0xf || self.ui & 0x30 != 0 && self.ui & 0x30 != s.ui & 0x30 { return false; }
        if self.sw > s.sw || self.wdp > s.wdp || self.hdp > s.hdp { return false; }
        if self.layout2 & 3 != 0 && self.layout2 & 3 != s.layout2 & 3 { return false; }
        if self.color & 3 != 0 && self.color & 3 != s.color & 3 || self.color & 0xc != 0 && self.color & 0xc != s.color & 0xc { return false; }
        if differ(self.orientation as u16, s.orientation as u16) || differ(self.touch as u16, s.touch as u16) { return false; }
        let (k, sk) = (self.input & 3, s.input & 3);
        // «клавиатура открыта» годится и для экранной
        if k != 0 && sk != 0 && k != sk && !(k == 1 && sk == 3) { return false; }
        let (n, sn) = (self.input & 0xc, s.input & 0xc);
        if n != 0 && sn != 0 && n != sn || differ(self.keyboard as u16, s.keyboard as u16) || differ(self.navigation as u16, s.navigation as u16) { return false; }
        if self.width > s.width || self.height > s.height { return false; }
        self.sdk <= s.sdk && !(self.minor != 0 && self.minor != s.minor)
    }
    /// Лучше ли этот вариант, чем `o`; оба годятся.
    pub fn better(&self, o: &Config, r: &Config) -> bool {
        macro_rules! set { ($a:expr, $b:expr, $r:expr) => { if $a != $b && $r != 0 { return $a != 0; } }; }
        set!(self.mcc, o.mcc, r.mcc);
        set!(self.mnc, o.mnc, r.mnc);
        if r.lang != [0; 2] && (self.lang != o.lang || self.country != o.country || self.variant != o.variant) { let (a, b) = (self.near(r), o.near(r)); if a != b { return a > b; } }
        set!(self.layout & 0xc0, o.layout & 0xc0, r.layout & 0xc0);
        if self.sw != o.sw { return self.sw > o.sw; }
        if self.wdp != o.wdp || self.hdp != o.hdp {
            let d = |c: &Config| (if r.wdp != 0 { r.wdp as i32 - c.wdp as i32 } else { 0 }) + if r.hdp != 0 { r.hdp as i32 - c.hdp as i32 } else { 0 };
            if d(self) != d(o) { return d(self) < d(o); }
        }
        let (a, b) = (self.layout & 0xf, o.layout & 0xf);
        if a != b && r.layout & 0xf != 0 { return a > b; }
        set!(self.layout & 0x30, o.layout & 0x30, r.layout & 0x30);
        set!(self.layout2 & 3, o.layout2 & 3, r.layout2 & 3);
        set!(self.color & 3, o.color & 3, r.color & 3);
        set!(self.color & 0xc, o.color & 0xc, r.color & 0xc);
        set!(self.orientation, o.orientation, r.orientation);
        set!(self.ui & 0xf, o.ui & 0xf, r.ui & 0xf);
        set!(self.ui & 0x30, o.ui & 0x30, r.ui & 0x30);
        if self.density != o.density {
            const ANY: u32 = 0xfffe;
            let or = |d: u16| if d == 0 { 160 } else { d as u32 };
            let (a, b, mut q) = (or(self.density), or(o.density), or(r.density));
            if a == ANY || b == ANY { return a == ANY; }
            if q == ANY { q = 160; }
            let (hi, lo) = (a.max(b), a.min(b));
            if hi != lo {
                if q >= hi { return a > b; }
                if lo >= q { return a < b; }
                // уменьшать вдвое лучше, чем увеличивать
                return if (2 * lo as i64 - q as i64) * hi as i64 > q as i64 * q as i64 { a < b } else { a > b };
            }
        }
        set!(self.touch, o.touch, r.touch);
        let (a, b, q) = (self.input & 3, o.input & 3, r.input & 3);
        if a != b && q != 0 { if a == 0 { return false; } if b == 0 { return true; } return a == q; }
        set!(self.input & 0xc, o.input & 0xc, r.input & 0xc);
        set!(self.keyboard, o.keyboard, r.keyboard);
        set!(self.navigation, o.navigation, r.navigation);
        if self.width != o.width || self.height != o.height { let d = |c: &Config| (r.width as i32 - c.width as i32) + (r.height as i32 - c.height as i32); if d(self) != d(o) { return d(self) < d(o); } }
        if self.sdk != o.sdk && r.sdk != 0 { return self.sdk > o.sdk; }
        set!(self.minor, o.minor, r.minor);
        false
    }
    /// Близость языка: точная страна, потом родитель региона, потом без страны, потом чужая.
    fn near(&self, r: &Config) -> u32 {
        if self.lang == [0; 2] { return 0; }
        let v = (self.variant == r.variant) as u32;
        let c = if self.country == r.country && r.country != [0; 2] { 5 } else if self.country == [0; 2] { if &r.country == b"US" && &r.lang == b"en" { 5 } else { 3 } }
            else { let u = unpack(self.country, b'0'); let us = &r.country == b"US" || &r.country == b"ES" || &r.country == b"PT"; if matches!(u.as_str(), "001" | "419" | "150") && !us { 4 } else { 1 } };
        1 + c * 2 + v
    }
}
fn pack(b: &[u8], base: u8) -> [u8; 2] {
    match b.len() { 2 => [b[0], b[1]], 3 => { let x = |i: usize| (b[i].wrapping_sub(base)) & 0x7f; [0x80 | x(2) << 2 | x(1) >> 3, x(1) << 5 | x(0)] } _ => [0; 2] }
}
fn unpack(c: [u8; 2], base: u8) -> String {
    if c[0] & 0x80 == 0 { return c.iter().filter(|&&x| x != 0).map(|&x| x as char).collect(); }
    [c[1] & 0x1f, (c[1] & 0xe0) >> 5 | (c[0] & 3) << 3, (c[0] & 0x7c) >> 2].iter().map(|x| (x + base) as char).collect()
}
/// Письменность: у части языков зависит от страны.
fn script(c: &Config) -> [u8; 4] {
    if c.script != [0; 4] { return c.script; }
    match &c.lang { b"zh" if matches!(&c.country, b"TW" | b"HK" | b"MO") => *b"Hant", b"zh" => *b"Hans", b"sr" => *b"Cyrl", b"ru" | b"uk" | b"be" | b"bg" | b"kk" | b"mk" => *b"Cyrl", b"ar" | b"fa" | b"ur" => *b"Arab", _ => *b"Latn" }
}

// ---- таблица ----

pub struct TypeChunk { pub config: Config, b: &'static [u8], count: usize, start: usize, at: usize, sparse: bool, narrow: bool }
impl TypeChunk {
    fn entry(&self, i: usize) -> Option<&'static [u8]> {
        let o = if self.sparse {
            let mut r = 0..self.count;
            loop { if r.is_empty() { return None; } let m = (r.start + r.end) / 2; match (u16_(self.b, self.at + m * 4) as usize).cmp(&i) { Ordering::Equal => break u16_(self.b, self.at + m * 4 + 2) as usize * 4, Ordering::Less => r.start = m + 1, Ordering::Greater => r.end = m } }
        } else {
            if i >= self.count { return None; }
            if self.narrow { match u16_(self.b, self.at + i * 2) { 0xffff => return None, x => x as usize * 4 } } else { match u32_(self.b, self.at + i * 4) { u32::MAX => return None, x => x as usize } }
        };
        self.b.get(self.start + o..)
    }
}
#[derive(Default)]
pub struct Type { flags: &'static [u8], pub chunks: Vec<TypeChunk> }
pub struct Package { pub id: u8, pub name: String, types: Option<Pool>, pub keys: Option<Pool>, pub list: Vec<Type>, libs: Vec<(u8, String)>, offset: usize }
impl Package {
    fn read(b: &'static [u8], head: usize) -> Package {
        let name: Vec<u16> = (0..128).map(|i| u16_(b, 12 + i * 2)).take_while(|&c| c != 0).collect();
        let pool = |o: u32| if o == 0 { None } else { b.get(o as usize..).and_then(|x| Pool::new(&x[..(u32_(x, 4) as usize).min(x.len())])) };
        let mut p = Package { id: u32_(b, 8) as u8, name: String::from_utf16_lossy(&name), types: pool(u32_(b, 268)), keys: pool(u32_(b, 276)), list: vec![], libs: vec![], offset: if head >= 288 { u32_(b, 284) as usize } else { 0 } };
        for (k, h, c) in chunks(b, head, b.len()) {
            match k {
                0x202 | 0x201 => {
                    let id = u8_(c, 8) as usize;
                    if id == 0 { continue; }
                    while p.list.len() < id { p.list.push(Type::default()); }
                    if k == 0x202 { p.list[id - 1].flags = &c[h.min(c.len())..]; continue; }
                    let f = u8_(c, 9);
                    p.list[id - 1].chunks.push(TypeChunk { config: Config::read(&c[20..]), b: c, count: u32_(c, 12) as usize, start: u32_(c, 16) as usize, at: h, sparse: f & 1 != 0, narrow: f & 2 != 0 });
                }
                0x203 => for i in 0..u32_(c, 8) as usize { let o = h + i * 260; let n: Vec<u16> = (0..128).map(|j| u16_(c, o + 4 + j * 2)).take_while(|&c| c != 0).collect(); p.libs.push((u32_(c, o) as u8, String::from_utf16_lossy(&n))); },
                _ => {}
            }
        }
        p
    }
    pub fn type_name(&self, t: usize) -> Option<String> { self.types?.text(t.checked_sub(self.offset)?) }
}

/// Один файл с ресурсами: APK или голая таблица.
pub struct Apk { pub path: String, pub zip: Option<&'static Zip>, pub pool: Option<Pool>, pub packages: Vec<Package>, pub dir: bool, files: Mutex<HashMap<u32, &'static [u8]>> }
impl Apk {
    fn table(b: &'static [u8]) -> (Option<Pool>, Vec<Package>) {
        let (mut pool, mut packages) = (None, vec![]);
        for (k, h, c) in chunks(b, u16_(b, 2) as usize, b.len()) { match k { 1 => pool = pool.or(Pool::new(c)), 0x200 => packages.push(Package::read(c, h)), _ => {} } }
        (pool, packages)
    }
    pub fn empty(path: &str) -> &'static Apk { Box::leak(Box::new(Apk { path: path.into(), zip: None, pool: None, packages: vec![], dir: false, files: Mutex::default() })) }
    /// Таблица и архив живут, пока живёт процесс: их открывают один раз.
    pub fn open(path: &str) -> Result<&'static Apk, String> {
        static ALL: Mutex<Option<HashMap<(String, i64), &'static Apk>>> = Mutex::new(None);
        let time = crate::posix::stat(path, true).map(|s| s.mtime.0).unwrap_or(0);
        let k = (path.to_string(), time);
        if let Some(a) = ALL.lock().unwrap().get_or_insert_with(HashMap::new).get(&k) { return Ok(a); }
        let zip = open_zip(path)?;
        let (pool, packages) = match zip.find("resources.arsc") { Some(e) => Apk::table(zip.keep(&e)?), None => (None, vec![]) };
        let a: &'static Apk = Box::leak(Box::new(Apk { path: path.into(), zip: Some(zip), pool, packages, dir: false, files: Mutex::default() }));
        ALL.lock().unwrap().as_mut().unwrap().insert(k, a);
        Ok(a)
    }
    pub fn arsc(b: Vec<u8>, path: &str) -> &'static Apk { let (pool, packages) = Apk::table(Box::leak(b.into())); Box::leak(Box::new(Apk { path: path.into(), zip: None, pool, packages, dir: false, files: Mutex::default() })) }
    pub fn file(&self, name: &str) -> Option<&'static [u8]> { let z = self.zip?; let e = z.find(name)?;
        if e.method == 0 { return z.keep(&e).ok(); }
        let mut m = self.files.lock().unwrap();
        if let Some(b) = m.get(&e.head) { return Some(b); }
        let b = z.keep(&e).ok()?;
        m.insert(e.head, b);
        Some(b)
    }
}

// ---- значения ----

pub const NULL: u8 = 0;
pub const REFERENCE: u8 = 1;
pub const ATTRIBUTE: u8 = 2;
pub const STRING: u8 = 3;
pub const EMPTY: u32 = 1;
#[derive(Clone, Copy, Default, Debug)]
pub struct Value { pub kind: u8, pub data: u32 }
impl Value {
    fn read(b: &[u8], o: usize) -> Value { Value { kind: u8_(b, o + 3), data: u32_(b, o + 4) } }
    pub fn missing(self) -> bool { self.kind == NULL && self.data != EMPTY }
}
/// Найденное значение: из какого файла (-1 — ниоткуда), под какую плотность, от каких настроек зависит, последняя ссылка.
#[derive(Clone, Copy, Debug)]
pub struct Found { pub v: Value, pub cookie: i32, pub density: u16, pub flags: u32, pub res: u32 }
#[derive(Clone, Copy)]
pub struct BagEntry { pub key: u32, pub v: Value, pub cookie: i32, pub style: u32 }
pub struct Bag { pub e: Vec<BagEntry>, pub flags: u32 }

struct Row { b: &'static [u8], cookie: usize, density: u16, flags: u32, pkg: &'static Package, libs: usize }
struct Loaded { apk: usize, pkg: &'static Package, id: u8, best: Vec<Vec<&'static TypeChunk>>, map: HashMap<u8, u8> }
#[derive(Default)]
pub struct Manager { pub apks: Vec<&'static Apk>, pub config: Config, pkgs: Vec<Loaded>, bags: HashMap<u32, Option<Arc<Bag>>> }
// таблицы только читаются, изменяемая часть под замком AssetManager в Java
unsafe impl Send for Manager {}

impl Manager {
    pub fn set(&mut self, apks: Vec<&'static Apk>) {
        self.apks = apks;
        self.pkgs.clear();
        let mut next = 2;
        for (i, a) in self.apks.iter().enumerate() {
            for p in &a.packages {
                let id = if p.id == 0 { next += 1; next - 1 } else { p.id };
                self.pkgs.push(Loaded { apk: i, pkg: p, id, best: vec![], map: HashMap::new() });
            }
        }
        // общие библиотеки: номер пакета при сборке → номер здесь
        let by: HashMap<&str, u8> = self.pkgs.iter().map(|l| (l.pkg.name.as_str(), l.id)).collect();
        for l in &mut self.pkgs { l.map = l.pkg.libs.iter().filter_map(|(b, n)| Some((*b, *by.get(n.as_str())?))).collect(); if l.pkg.id == 0 { l.map.insert(0, l.id); } }
        self.refilter();
    }
    pub fn configure(&mut self, c: Config) { if c != self.config { self.config = c; self.refilter(); } }
    fn refilter(&mut self) {
        self.bags.clear();
        for l in &mut self.pkgs { l.best = l.pkg.list.iter().map(|t| t.chunks.iter().filter(|c| c.config.matches(&self.config)).collect()).collect(); }
    }
    fn row(&self, id: u32, density: u16) -> Option<Row> {
        let (p, t, e) = ((id >> 24) as u8, (id >> 16 & 0xff) as usize, (id & 0xffff) as usize);
        if t == 0 { return None; }
        let mut want = self.config;
        if density != 0 { want.density = density; }
        let mut best: Option<(&'static TypeChunk, &'static [u8], usize)> = None;
        let mut flags = 0;
        for (n, l) in self.pkgs.iter().enumerate().filter(|(_, l)| l.id == p) {
            let Some(list) = l.best.get(t - 1) else { continue };
            flags |= u32_(l.pkg.list[t - 1].flags, e * 4) & 0x3fff_ffff;
            for c in list {
                if best.is_some_and(|b| !c.config.better(&b.0.config, &want)) { continue; }
                if let Some(b) = c.entry(e) { best = Some((c, b, n)); }
            }
        }
        let (c, b, n) = best?;
        Some(Row { b, cookie: self.pkgs[n].apk, density: c.config.density, flags, pkg: self.pkgs[n].pkg, libs: n })
    }
    /// Ссылки на ресурсы общих библиотек пересчитать на номера этого процесса.
    fn fix(&self, n: usize, mut v: Value) -> Value {
        if v.kind == 7 || v.kind == 8 { v.kind -= 6; } else if !(v.kind == REFERENCE || v.kind == ATTRIBUTE) || v.data >> 24 != 0 || v.data == 0 { return v; }
        v.data = self.fix_id(n, v.data);
        v
    }
    fn fix_id(&self, n: usize, id: u32) -> u32 { self.pkgs[n].map.get(&((id >> 24) as u8)).map_or(id, |&p| id & 0xff_ffff | (p as u32) << 24) }
    pub fn get(&self, id: u32, bag_ok: bool, density: u16) -> Option<Found> {
        let r = self.row(id, density)?;
        let f = u16_(r.b, 2);
        let v = if f & 1 != 0 { if !bag_ok { return None; } Value { kind: REFERENCE, data: id } } else if f & 8 != 0 { self.fix(r.libs, Value { kind: (f >> 8) as u8, data: u32_(r.b, 4) }) } else { self.fix(r.libs, Value::read(r.b, u16_(r.b, 0) as usize)) };
        Some(Found { v, cookie: r.cookie as i32, density: r.density, flags: r.flags, res: id })
    }
    /// Пройти по ссылкам до самого значения.
    pub fn resolve(&self, mut f: Found) -> Found {
        for _ in 0..20 {
            if f.v.kind != REFERENCE || f.v.data == 0 { break; }
            f.res = f.v.data;
            let Some(n) = self.get(f.v.data, true, 0) else { break };
            let same = n.v.kind == REFERENCE && n.v.data == f.v.data;
            f = Found { flags: f.flags | n.flags, res: f.v.data, ..n };
            if same { break; }
        }
        f
    }
    pub fn bag(&mut self, id: u32) -> Option<Arc<Bag>> { self.bag_at(id, 0) }
    fn bag_at(&mut self, id: u32, depth: u32) -> Option<Arc<Bag>> {
        if id == 0 || depth > 64 { return None; }
        if let Some(b) = self.bags.get(&id) { return b.clone(); }
        let b = self.make_bag(id, depth);
        self.bags.insert(id, b.clone());
        b
    }
    fn make_bag(&mut self, id: u32, depth: u32) -> Option<Arc<Bag>> {
        let r = self.row(id, 0)?;
        if u16_(r.b, 2) & 1 == 0 { return None; }
        let (at, mut parent, n) = (u16_(r.b, 0) as usize, u32_(r.b, 8), u32_(r.b, 12) as usize);
        if parent >> 24 == 0 && parent != 0 || self.pkgs[r.libs].map.contains_key(&((parent >> 24) as u8)) { parent = self.fix_id(r.libs, parent); }
        let mut own: Vec<BagEntry> = Vec::with_capacity(n);
        for i in 0..n.min(r.b.len() / 12) {
            let o = at + i * 12;
            let mut key = u32_(r.b, o);
            // 0x01xx0000 с пустым типом — служебные ключи (порядок в массиве, границы атрибута)
            if key & 0xff_0000 != 0 { key = self.fix_id(r.libs, key); }
            own.push(BagEntry { key, v: self.fix(r.libs, Value::read(r.b, o + 4)), cookie: r.cookie as i32, style: id });
        }
        let mut flags = r.flags;
        if parent != 0 && parent != id {
            if let Some(p) = self.bag_at(parent, depth + 1) {
                flags |= p.flags;
                own.sort_by_key(|e| e.key);
                let (mut i, mut j, mut all) = (0, 0, Vec::with_capacity(own.len() + p.e.len()));
                while i < own.len() || j < p.e.len() {
                    if j >= p.e.len() || i < own.len() && own[i].key <= p.e[j].key { if j < p.e.len() && own[i].key == p.e[j].key { j += 1; } all.push(own[i]); i += 1; } else { all.push(p.e[j]); j += 1; }
                }
                own = all;
            }
        } else if own.windows(2).any(|w| w[0].key > w[1].key) { own.sort_by_key(|e| e.key); }
        Some(Arc::new(Bag { e: own, flags }))
    }
    /// Пакет, тип и имя ресурса.
    pub fn name(&self, id: u32) -> Option<(String, String, String)> {
        let r = self.row(id, 0)?;
        let key = if u16_(r.b, 2) & 8 != 0 { u16_(r.b, 0) as u32 } else { u32_(r.b, 4) };
        Some((r.pkg.name.clone(), r.pkg.type_name((id >> 16 & 0xff) as usize - 1)?, r.pkg.keys?.text(key as usize)?))
    }
    pub fn find(&self, name: &str, ty: &str, pkg: &str) -> u32 {
        let (pkg, rest) = match name.split_once(':') { Some((p, r)) => (p, r), None => (pkg, name) };
        let (ty, name) = match rest.split_once('/') { Some(x) => x, None => (ty, rest) };
        let ty = ty.strip_prefix('^').unwrap_or(ty);
        for l in self.pkgs.iter().filter(|l| l.pkg.name == pkg) {
            // имя пространства имён стиля в таблице — «^attr-private»
            for (i, t) in l.pkg.list.iter().enumerate() {
                let Some(n) = l.pkg.type_name(i) else { continue };
                if n != ty && n.strip_prefix('^') != Some(ty) && !(ty == "attr" && n == "^attr-private") { continue; }
                let Some(key) = index_of(l.pkg, name) else { continue };
                for c in &t.chunks {
                    for e in 0..if c.sparse { t.flags.len() / 4 } else { c.count } {
                        if let Some(b) = c.entry(e) { let k = if u16_(b, 2) & 8 != 0 { u16_(b, 0) as u32 } else { u32_(b, 4) }; if k == key { return (l.id as u32) << 24 | (i as u32 + 1) << 16 | e as u32; } }
                    }
                }
            }
        }
        0
    }
    pub fn packages(&self) -> Vec<(u8, String)> { self.pkgs.iter().map(|l| (l.id, l.pkg.name.clone())).collect() }
    pub fn locales(&self, no_system: bool) -> Vec<String> {
        let mut s = std::collections::BTreeSet::new();
        for l in &self.pkgs { if no_system && l.pkg.id == 1 { continue; } for t in &l.pkg.list { for c in &t.chunks { let x = c.config.locale(); if !x.is_empty() { s.insert(x); } } } }
        s.into_iter().collect()
    }
    pub fn package_config(&self, id: u32) -> Option<&'static Package> { self.pkgs.iter().find(|l| l.id as u32 == id >> 24).map(|l| l.pkg) }
}
fn index_of(p: &'static Package, name: &str) -> Option<u32> {
    // имён десятки тысяч, а ищут их по одному: указатель строится один раз на пакет
    static IDX: OnceLock<Mutex<HashMap<usize, Arc<HashMap<String, u32>>>>> = OnceLock::new();
    let k = p as *const _ as usize;
    let mut g = IDX.get_or_init(Default::default).lock().unwrap();
    let m = g.entry(k).or_insert_with(|| Arc::new(p.keys.map_or(HashMap::new(), |k| (0..k.count).rev().filter_map(|i| Some((k.text(i)?, i as u32))).collect())));
    m.get(name).copied()
}

// ---- темы ----

#[derive(Default, Clone)]
pub struct Theme { m: HashMap<u32, (Value, i32, u32)>, pub flags: u32 }
impl Theme {
    pub fn apply(&mut self, m: &mut Manager, style: u32, force: bool) -> bool {
        let Some(b) = m.bag(style) else { return false };
        self.flags |= b.flags;
        for e in &b.e {
            if e.v.missing() { if force { self.m.remove(&e.key); } continue; }
            if force { self.m.insert(e.key, (e.v, e.cookie, b.flags)); } else { self.m.entry(e.key).or_insert((e.v, e.cookie, b.flags)); }
        }
        true
    }
    pub fn clear(&mut self) { self.m.clear(); self.flags = 0; }
    /// Значение атрибута темы: по ссылкам на другие атрибуты проходит, по ссылкам на ресурсы — нет.
    pub fn get(&self, mut attr: u32) -> Option<Found> {
        let mut flags = 0;
        for _ in 0..20 {
            let &(v, cookie, f) = self.m.get(&attr)?;
            flags |= f;
            if v.kind == ATTRIBUTE { attr = v.data; continue; }
            if v.missing() { return None; }
            return Some(Found { v, cookie, density: 0, flags, res: 0 });
        }
        None
    }
    pub fn resolve(&self, m: &Manager, f: Found) -> Option<Found> {
        if f.v.kind == ATTRIBUTE { let g = self.get(f.v.data)?; return Some(m.resolve(Found { flags: f.flags | g.flags, ..g })); }
        Some(m.resolve(f))
    }
}

/// Откуда брать значения атрибутов: разметка, её стиль, стиль по умолчанию, тема.
pub struct Sources<'a> { pub xml: Option<&'a XmlState>, pub values: Option<&'a [i32]>, pub theme: Option<&'a Theme>, pub style_attr: u32, pub style_res: u32, /** Только атрибуты разметки, без её стиля. */ pub plain: bool }
pub const FIELDS: usize = 7;
/// Заполняет по семь чисел на атрибут и список номеров непустых. Возвращает их количество.
pub fn style(m: &mut Manager, s: Sources, attrs: &[i32], out: &mut [i32], mut index: Option<&mut [i32]>) -> usize {
    let (mut def, mut def_flags) = (s.style_res, 0);
    if s.style_attr != 0 { if let Some(f) = s.theme.and_then(|t| t.get(s.style_attr)) { if f.v.kind == REFERENCE { def = f.v.data; def_flags = f.flags; } } }
    let def_bag = m.bag(def);
    let mut own = 0;
    let mut own_flags = 0;
    if let Some(x) = s.xml.filter(|_| !s.plain) { if let Some(v) = x.style() { if v.kind == ATTRIBUTE { if let Some(f) = s.theme.and_then(|t| t.get(v.data)) { if f.v.kind == REFERENCE { own = f.v.data; own_flags = f.flags; } } } else if v.kind == REFERENCE { own = v.data; } } }
    let own_bag = m.bag(own);
    let xml: Vec<(u32, Value)> = s.xml.map_or(vec![], |x| (0..x.attrs()).map(|i| (x.attr_res(i), x.attr_value(i))).filter(|x| x.0 != 0).collect());
    let mut n = 0;
    for (i, &attr) in attrs.iter().enumerate() {
        let attr = attr as u32;
        let mut f = Found { v: Value::default(), cookie: -1, density: 0, flags: 0, res: 0 };
        let mut src = 0;
        if let Some(v) = s.values.and_then(|v| v.get(i)) { if *v != 0 { f.v = Value { kind: ATTRIBUTE, data: *v as u32 }; } }
        if let Some(x) = xml.iter().find(|x| x.0 == attr) { f.v = x.1; src = s.xml.unwrap().source; }
        for (b, fl) in [(&own_bag, own_flags), (&def_bag, def_flags)] {
            if !f.v.missing() { break; }
            if let Some(b) = b { if let Ok(k) = b.e.binary_search_by_key(&attr, |e| e.key) { let e = b.e[k]; f = Found { v: e.v, cookie: e.cookie, density: 0, flags: b.flags | fl, res: 0 }; src = e.style; } }
        }
        if f.v.kind != NULL {
            let was = f;
            f = match s.theme { Some(t) => t.resolve(m, f).unwrap_or(was), None => m.resolve(f) };
            // ссылка на атрибут, которого в теме нет
            if s.theme.is_none() && f.v.kind == ATTRIBUTE { f = was; }
        } else if f.v.data != EMPTY { if let Some(t) = s.theme { if let Some(g) = t.get(attr) { f = m.resolve(g); } } }
        if f.v.kind == REFERENCE && f.v.data == 0 { f = Found { v: Value::default(), cookie: -1, density: 0, flags: f.flags, res: 0 }; }
        let o = &mut out[i * FIELDS..(i + 1) * FIELDS];
        o.copy_from_slice(&[f.v.kind as i32, f.v.data as i32, if f.cookie < 0 { -1 } else { f.cookie + 1 }, f.res as i32, f.flags as i32, f.density as i32, src as i32]);
        if !f.v.missing() { n += 1; if let Some(x) = index.as_deref_mut() { x[n] = i as i32; } }
    }
    if let Some(x) = index { x[0] = n as i32; }
    n
}

// ---- двоичный XML ----

pub struct Xml { b: &'static [u8], pub pool: Pool, ids: &'static [u8], first: usize, own: Option<*mut [u8]> }
unsafe impl Send for Xml {}
impl Drop for Xml { fn drop(&mut self) { if let Some(p) = self.own { drop(unsafe { Box::from_raw(p) }); } } }
impl Xml {
    /// Копия файла живёт вместе с разбором.
    pub fn owned(b: Vec<u8>) -> Option<Xml> {
        let p = Box::into_raw(b.into_boxed_slice());
        match Xml::new(unsafe { &*p }) { Some(mut x) => { x.own = Some(p); Some(x) } None => { drop(unsafe { Box::from_raw(p) }); None } }
    }
    pub fn new(b: &'static [u8]) -> Option<Xml> {
        if u16_(b, 0) != 3 { return None; }
        let (mut at, mut pool, mut ids) = (u16_(b, 2) as usize, None, &b[..0]);
        while at + 8 <= b.len() {
            let n = u32_(b, at + 4) as usize;
            if n < 8 || at + n > b.len() { return None; }
            match u16_(b, at) { 1 => pool = pool.or(Pool::new(&b[at..at + n])), 0x180 => ids = &b[at + 8..at + n], 0x100..=0x17f => break, _ => {} }
            at += n;
        }
        Some(Xml { b, pool: pool?, ids, first: at, own: None })
    }
}
/// Место чтения. События: 0 начало, 1 конец, 2 тег, 3 конец тега, 4 текст, 0x100/0x101 — пространства имён.
pub struct XmlState { pub x: Arc<Xml>, at: usize, next: usize, pub event: i32, pub source: u32 }
impl XmlState {
    pub fn new(x: Arc<Xml>, source: u32) -> XmlState { let next = x.first; XmlState { x, at: 0, next, event: 0, source } }
    pub fn restart(&mut self) { self.next = self.x.first; self.event = 0; }
    pub fn step(&mut self) -> i32 {
        if self.event == 1 { return 1; }
        let b = self.x.b;
        loop {
            let (at, n) = (self.next, u32_(b, self.next + 4) as usize);
            if at + 16 > b.len() || n < 8 || at + n > b.len() { self.event = 1; return 1; }
            self.next = at + n;
            self.event = match u16_(b, at) { 0x100 => 0x100, 0x101 => 0x101, 0x102 => 2, 0x103 => 3, 0x104 => 4, _ => continue };
            self.at = at;
            return self.event;
        }
    }
    fn ext(&self) -> usize { self.at + u16_(self.x.b, self.at + 2) as usize }
    pub fn line(&self) -> i32 { if self.event < 2 { -1 } else { u32_(self.x.b, self.at + 8) as i32 } }
    pub fn ns(&self) -> i32 { if matches!(self.event, 2 | 3) { u32_(self.x.b, self.ext()) as i32 } else { -1 } }
    pub fn name(&self) -> i32 { if matches!(self.event, 2 | 3) { u32_(self.x.b, self.ext() + 4) as i32 } else { -1 } }
    pub fn text(&self) -> i32 { if self.event == 4 { u32_(self.x.b, self.ext()) as i32 } else { -1 } }
    pub fn attrs(&self) -> usize { if self.event == 2 { u16_(self.x.b, self.ext() + 12) as usize } else { 0 } }
    fn attr(&self, i: usize) -> Option<usize> { if i >= self.attrs() { return None; } let e = self.ext(); Some(e + u16_(self.x.b, e + 8) as usize + i * u16_(self.x.b, e + 10) as usize) }
    /// Поле атрибута: 0 пространство, 1 имя, 2 исходная строка.
    pub fn attr_field(&self, i: usize, k: usize) -> i32 { self.attr(i).map_or(-1, |o| u32_(self.x.b, o + k * 4) as i32) }
    pub fn attr_value(&self, i: usize) -> Value { self.attr(i).map_or(Value::default(), |o| Value::read(self.x.b, o + 12)) }
    pub fn attr_res(&self, i: usize) -> u32 { u32_(self.x.ids, self.attr_field(i, 1).max(0) as usize * 4) }
    /// 7 — номер `id`, 8 — `class`, 9 — `style` (по полуслову от начала описания тега).
    pub fn special(&self, k: usize) -> Option<usize> { if self.event != 2 { return None; } (u16_(self.x.b, self.ext() + k * 2) as usize).checked_sub(1) }
    pub fn style(&self) -> Option<Value> { self.special(9).map(|i| self.attr_value(i)) }
}
