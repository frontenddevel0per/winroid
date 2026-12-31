//! Видео и звук. Декодирует сама Windows (Media Foundation) — своих кодеков и чужих библиотек с ними не держим; звук уходит в микшер системы.
//! Java-половина — `support/app/droid/Codec.java`, `Media.java` и двойники `android.media.*`: там состояния и буферы, здесь данные.
use crate::{gfx::Layer, joff, heap, natives::{android::node::layer_of, Table, A}, thread::*};
use skia_safe::{images, AlphaType, ColorType, Data, ImageInfo};
use std::{collections::{HashMap, VecDeque}, sync::{Arc, Condvar, Mutex}, time::{Duration, Instant}};
mod audio;
#[cfg(windows)]
mod mf;
#[cfg(not(windows))]
mod mf { pub fn types() -> Vec<&'static str> { vec![] } pub fn open(_: &super::Setup) -> Option<Box<dyn super::Dec>> { None } }

pub struct Setup { pub mime: String, pub w: i32, pub h: i32, pub rate: i32, pub ch: i32, pub adts: bool, pub csd: Vec<u8>, pub turn: i32 }
/// Кадр NV12: плоскость яркости и общая плоскость цвета, `h` строк яркости. `crop` — что показывать.
pub struct Pic { pub stride: usize, pub h: usize, pub crop: [i32; 4], pub hd: bool, pub full: bool, pub data: Vec<u8> }
pub enum Body { Pic(Pic), Pcm { rate: i32, ch: i32, data: Vec<u8> } }
/// Декодер одного потока. Живёт в своём потоке ОС.
pub trait Dec { fn push(&mut self, data: &[u8], pts: i64, out: &mut Vec<(i64, Body)>) -> Result<(), String>; fn drain(&mut self, out: &mut Vec<(i64, Body)>) -> Result<(), String>; fn flush(&mut self); }

/// Несжатый звук тоже спрашивают у «кодека».
struct Raw(i32, i32);
impl Dec for Raw { fn push(&mut self, d: &[u8], pts: i64, out: &mut Vec<(i64, Body)>) -> Result<(), String> { out.push((pts, Body::Pcm { rate: self.0, ch: self.1, data: d.to_vec() })); Ok(()) } fn drain(&mut self, _: &mut Vec<(i64, Body)>) -> Result<(), String> { Ok(()) } fn flush(&mut self) {} }
fn open(s: &Setup) -> Option<Box<dyn Dec>> { if s.mime == "audio/raw" { Some(Box::new(Raw(s.rate, s.ch))) } else { mf::open(s) } }

struct Unit { data: Vec<u8>, pts: i64, flags: i32 }
struct Item { id: i32, pts: i64, flags: i32, body: Option<Arc<Body>> }
/// Формат ответа: ширина, высота, строка, строк, видимая часть / частота, каналы.
type Format = [i32; 8];
fn format(b: &Body) -> Format { match b { Body::Pic(p) => [p.crop[2] - p.crop[0], p.crop[3] - p.crop[1], p.stride as i32, p.h as i32, p.crop[0], p.crop[1], p.crop[2], p.crop[3]], Body::Pcm { rate, ch, .. } => [*rate, *ch, 0, 0, 0, 0, 0, 0] } }
#[derive(Default)]
struct State { input: VecDeque<Unit>, out: VecDeque<Item>, held: HashMap<i32, Item>, fmt: Format, told: Format, age: u64, next: i32, broken: bool, ended: bool, closed: bool, layer: Option<Arc<Layer>>, show: VecDeque<(i64, Arc<Body>)> }
pub struct Codec { s: Mutex<State>, cv: Condvar, turn: i32 }
const INPUTS: usize = 6;

impl Codec {
    fn new(setup: Setup, layer: Option<Arc<Layer>>) -> Result<Arc<Codec>, ()> {
        let c = Arc::new(Codec { s: Mutex::new(State { layer, ..Default::default() }), cv: Condvar::new(), turn: setup.turn }); let (tx, rx) = std::sync::mpsc::channel(); let me = c.clone();
        // декодер создаётся там же, где работает: COM привязан к потоку
        std::thread::Builder::new().name("codec".into()).spawn(move || { let d = open(&setup); let _ = tx.send(d.is_some()); if let Some(d) = d { me.work(d, setup) } }).map_err(|_| ())?;
        if rx.recv() != Ok(true) { return Err(()) } let me = c.clone(); std::thread::Builder::new().name("codec-show".into()).spawn(move || me.shows()).map_err(|_| ())?; Ok(c)
    }
    fn work(&self, mut d: Box<dyn Dec>, setup: Setup) {
        // сведения о потоке (SPS/PPS) — перед первым кадром и после каждой перемотки
        let head = if setup.mime.starts_with("video/") { setup.csd } else { vec![] }; let (mut seen, mut fresh) = (0, true);
        loop {
            let (u, age) = {
                let mut s = self.s.lock().unwrap();
                loop { if s.closed { return } if s.out.len() + s.held.len() < 12 { if let Some(u) = s.input.pop_front() { break (u, s.age) } } s = self.cv.wait(s).unwrap(); }
            };
            self.cv.notify_all();
            if age != seen { d.flush(); seen = age; fresh = true; }
            let mut v = vec![]; let mut r = Ok(());
            if !u.data.is_empty() && u.flags & 2 == 0 { let data = if fresh && !head.is_empty() { fresh = false; [&head[..], &u.data].concat() } else { u.data }; r = d.push(&data, u.pts, &mut v); }
            if u.flags & 4 != 0 && r.is_ok() { let n = v.len(); r = d.drain(&mut v); if std::env::var_os("WR_CODEC").is_some() { eprintln!("кодек {}: в конце {} кадров", setup.mime, v.len() - n); } }
            let mut s = self.s.lock().unwrap(); if s.age != age { continue }
            if let Err(e) = r { eprintln!("кодек {}: {e}", setup.mime); s.broken = true; }
            for (pts, b) in v { s.fmt = format(&b); s.next += 1; let id = s.next; s.out.push_back(Item { id, pts, flags: 0, body: Some(Arc::new(b)) }); }
            if u.flags & 4 != 0 { s.next += 1; let id = s.next; s.out.push_back(Item { id, pts: u.pts, flags: 4, body: None }); }
            drop(s); self.cv.notify_all();
        }
    }
    /// Показать кадры в назначенное время.
    fn shows(&self) {
        let mut s = self.s.lock().unwrap();
        loop {
            if s.closed { return } let now = crate::natives::android::os::now_nanos(); let Some(&(at, _)) = s.show.front() else { s = self.cv.wait(s).unwrap(); continue };
            if at > now + 500_000 { s = self.cv.wait_timeout(s, Duration::from_nanos((at - now).min(500_000_000) as u64)).unwrap().0; continue }
            // опоздали — показываем самый свежий из просроченных
            let mut b = s.show.pop_front().unwrap().1; while s.show.front().is_some_and(|x| x.0 <= now) { b = s.show.pop_front().unwrap().1; }
            let l = s.layer.clone(); drop(s); if let (Some(l), Body::Pic(p)) = (l, &*b) { if let Some(i) = picture(p, self.turn) { l.show(i); } } drop(b); s = self.s.lock().unwrap();
        }
    }
    fn wait<T>(&self, us: i64, mut f: impl FnMut(&mut State) -> Option<T>) -> Option<T> {
        let end = (us >= 0).then(|| Instant::now() + Duration::from_micros(us as u64)); let mut s = self.s.lock().unwrap();
        loop { if let Some(x) = f(&mut s) { return Some(x) } let left = end.map_or(Duration::from_millis(500), |e| e.saturating_duration_since(Instant::now())); if left.is_zero() || s.closed { return None } s = self.cv.wait_timeout(s, left).unwrap().0; }
    }
}
/// NV12 → картинка, повёрнутая на `turn` градусов по часовой.
fn picture(p: &Pic, turn: i32) -> Option<skia_safe::Image> {
    let [l, t, r, b] = p.crop.map(|x| x.max(0) as usize); let (w, h) = (r.checked_sub(l)?, b.checked_sub(t)?); if w == 0 || h == 0 || p.data.len() < p.stride * p.h * 3 / 2 || r > p.stride || b > p.h { return None }
    let (ky, kr, kg1, kg2, kb, o) = match (p.hd, p.full) { (true, false) => (298, 459, -55, -136, 541, 16), (false, false) => (298, 409, -100, -208, 516, 16), (true, true) => (256, 403, -48, -120, 475, 0), (false, true) => (256, 359, -88, -183, 454, 0) };
    let mut v = vec![0u8; w * h * 4]; let uv = &p.data[p.stride * p.h..];
    for y in 0..h {
        let (a, c) = (&p.data[(y + t) * p.stride..][l..r], &uv[(y + t) / 2 * p.stride..][..p.stride.min(uv.len() - (y + t) / 2 * p.stride)]); let o_ = &mut v[y * w * 4..][..w * 4];
        for (x, (q, &yy)) in o_.chunks_exact_mut(4).zip(a).enumerate() {
            let k = (x + l) & !1; let (u, vv) = (c[k] as i32 - 128, c[k + 1] as i32 - 128); let yy = (yy as i32 - o) * ky + 128; let z = |n: i32| (n >> 8).clamp(0, 255) as u8; q.copy_from_slice(&[z(yy + kr * vv), z(yy + kg1 * u + kg2 * vv), z(yy + kb * u), 255]);
        }
    }
    let (v, w, h) = match turn.rem_euclid(360) { 90 | 180 | 270 => {
        let (nw, nh) = if turn.rem_euclid(180) == 0 { (w, h) } else { (h, w) }; let mut o = vec![0u8; v.len()];
        for y in 0..h { for x in 0..w { let (nx, ny) = match turn.rem_euclid(360) { 90 => (h - 1 - y, x), 180 => (w - 1 - x, h - 1 - y), _ => (y, w - 1 - x) }; o[(ny * nw + nx) * 4..][..4].copy_from_slice(&v[(y * w + x) * 4..][..4]); } } (o, nw, nh)
    } _ => (v, w, h) };
    images::raster_from_data(&ImageInfo::new((w as i32, h as i32), ColorType::RGBA8888, AlphaType::Opaque, None), Data::new_copy(&v), w * 4)
}
#[test]
fn picture_turns() {
    // чёрно-белый кадр 4×2, левый верхний угол белый
    let mut d = vec![16u8; 8]; d[0] = 235; d.extend([128; 4]); let p = Pic { stride: 4, h: 2, crop: [0, 0, 4, 2], hd: false, full: false, data: d };
    for (turn, size, at) in [(0, (4, 2), (0, 0)), (90, (2, 4), (1, 0)), (180, (4, 2), (3, 1)), (270, (2, 4), (0, 3))] { let i = picture(&p, turn).unwrap(); assert_eq!((i.width(), i.height()), size); let m = i.peek_pixels().unwrap(); assert_eq!(m.get_color(at).r(), 255, "{turn}"); assert_eq!(m.get_color((if at.0 == 0 { 1 } else { 0 }, at.1)).r(), 0); }
}

/// Приложение держит номер, а не адрес: закрытый кодек по старому номеру просто не найдётся.
static OPEN: Mutex<(i64, std::collections::BTreeMap<i64, Arc<Codec>>)> = Mutex::new((0, std::collections::BTreeMap::new()));
fn c(a: A) -> Arc<Codec> { OPEN.lock().unwrap().1.get(&a.j(0)).cloned().unwrap_or_else(|| Arc::new(Codec { s: Mutex::new(State { closed: true, broken: true, ..Default::default() }), cv: Condvar::new(), turn: 0 })) }
fn bytes(a: A, i: usize) -> Vec<u8> { if a.r(i) == 0 { vec![] } else { array::<u8>(a.r(i)).to_vec() } }
pub static CODEC: Table = &[
    ("Ldroid/Codec;->types()[Ljava/lang/String;", |t, _| { let v = t.safe(mf::types).into_iter().chain(["audio/raw"]).map(String::from).collect::<Vec<_>>(); Ok(t.string_array(&v)? as u64) }),
    ("Ldroid/Codec;->make(Ljava/lang/String;[I[BLandroid/view/Surface;)J", |t, a| {
        let n = array::<i32>(a.r(1)); let s = Setup { mime: text(a.r(0)), w: n[0], h: n[1], rate: n[2], ch: n[3], adts: n[4] != 0, turn: n[5], csd: bytes(a, 2) }; let l = if a.r(3) == 0 { None } else { layer_of(t, a.r(3))? };
        Ok(t.safe(|| Codec::new(s, l)).map_or(0, |c| { let mut o = OPEN.lock().unwrap(); o.0 += 1; let n = o.0; o.1.insert(n, c); n as u64 }))
    }),
    // место для входа: 1 — есть
    ("Ldroid/Codec;->room(JJ)Z", |t, a| { let c = c(a); let us = a.j(2); Ok(t.safe(|| c.wait(us, |s| (s.input.len() < INPUTS && !s.ended || s.broken).then_some(()))).is_some() as u64) }),
    ("Ldroid/Codec;->push(JLjava/nio/ByteBuffer;IIJI)V", |t, a| {
        let p = if a.r(2) == 0 { 0 } else { heap::get::<i64>(a.r(2), joff!(t, "Ljava/nio/Buffer;", "address", "J")) as u64 }; let (at, n) = (a.i(3).max(0) as u64, a.i(4).max(0) as usize); let data = if p == 0 || n == 0 { vec![] } else { unsafe { std::slice::from_raw_parts((p + at) as *const u8, n) }.to_vec() };
        let c = c(a); { let mut s = c.s.lock().unwrap(); s.ended |= a.i(7) & 4 != 0; s.input.push_back(Unit { data, pts: a.j(5), flags: a.i(7) }); } c.cv.notify_all(); Ok(0)
    }),
    // ответ: 0 — пока нет, 1 — кадр (`v` = номер, размер, время, флаги), 2 — сменился формат, −1 — сломался
    ("Ldroid/Codec;->pull(J[JJ)I", |t, a| {
        let c = c(a); let us = a.j(3); let r = t.safe(|| c.wait(us, |s| {
            if s.broken { return Some(Err(-1)) } let i = s.out.front()?; if let Some(b) = &i.body { let f = format(b); if f != s.told { s.told = f; return Some(Err(2)) } }
            let i = s.out.pop_front().unwrap(); let v = [i.id as i64, i.body.as_ref().map_or(0, |b| match &**b { Body::Pic(p) => p.data.len(), Body::Pcm { data, .. } => data.len() }) as i64, i.pts, i.flags as i64]; s.held.insert(i.id, i); Some(Ok(v))
        }));
        Ok(match r { None => 0, Some(Err(e)) => e as u32 as u64, Some(Ok(v)) => { array_mut::<i64>(a.r(2))[..4].copy_from_slice(&v); 1 } })
    }),
    ("Ldroid/Codec;->format(J)[I", |t, a| { let f = c(a).s.lock().unwrap().told; let r = t.array_of("I", 8)?; array_mut::<i32>(r).copy_from_slice(&f); Ok(r as u64) }),
    // данные кадра — в прямой буфер приложения
    // вид на ту же память: `MediaCodec` после отдачи буфера портит объект, а память ещё нужна
    ("Ldroid/Codec;->view(Ljava/nio/ByteBuffer;)Ljava/nio/ByteBuffer;", |t, a| { let p = heap::get::<i64>(a.r(0), joff!(t, "Ljava/nio/Buffer;", "address", "J")) as u64; let n = heap::get::<i32>(a.r(0), joff!(t, "Ljava/nio/Buffer;", "capacity", "I")) as u64; Ok(crate::arm::jni::direct(t, p, n)? as u64) }),
    ("Ldroid/Codec;->copy(JILjava/nio/ByteBuffer;)V", |t, a| {
        let p = heap::get::<i64>(a.r(3), joff!(t, "Ljava/nio/Buffer;", "address", "J")) as *mut u8; let room = heap::get::<i32>(a.r(3), joff!(t, "Ljava/nio/Buffer;", "capacity", "I")) as usize; let b = c(a).s.lock().unwrap().held.get(&a.i(2)).and_then(|i| i.body.clone());
        if let Some(b) = b { let d = match &*b { Body::Pic(p) => &p.data, Body::Pcm { data, .. } => data }; let n = d.len().min(room); unsafe { std::ptr::copy_nonoverlapping(d.as_ptr(), p, n) } } Ok(0)
    }),
    ("Ldroid/Codec;->pixels(JII[I)[I", |t, a| {
        let b = c(a).s.lock().unwrap().held.get(&a.i(2)).and_then(|i| i.body.clone()); let Some(b) = b else { return Ok(0) }; let turn = a.i(3); let Some(i) = t.safe(|| match &*b { Body::Pic(p) => picture(p, turn), _ => None }) else { return Ok(0) };
        let m = i.peek_pixels().unwrap(); let r = t.array_of("I", (i.width() * i.height()) as usize)?; for (o, p) in array_mut::<i32>(r).iter_mut().zip(m.bytes().unwrap().chunks_exact(4)) { *o = i32::from_be_bytes([255, p[0], p[1], p[2]]) } array_mut::<i32>(a.r(4))[..2].copy_from_slice(&[i.width(), i.height()]); Ok(r as u64)
    }),
    ("Ldroid/Codec;->give(JIZJ)V", |_, a| {
        let c = c(a); { let mut s = c.s.lock().unwrap(); if let Some(Item { body: Some(b), .. }) = s.held.remove(&a.i(2)) { if a.b(3) && s.layer.is_some() { let at = a.j(4); s.show.push_back((at, b)); } } } c.cv.notify_all(); Ok(0)
    }),
    ("Ldroid/Codec;->flush(J)V", |_, a| { let c = c(a); { let mut s = c.s.lock().unwrap(); s.age += 1; s.ended = false; s.input.clear(); s.out.clear(); s.held.clear(); s.show.clear(); } c.cv.notify_all(); Ok(0) }),
    ("Ldroid/Codec;->surface(JLandroid/view/Surface;)V", |t, a| { let l = if a.r(2) == 0 { None } else { layer_of(t, a.r(2))? }; c(a).s.lock().unwrap().layer = l; Ok(0) }),
    ("Ldroid/Codec;->close(J)V", |_, a| { let k = c(a); { let mut s = k.s.lock().unwrap(); s.closed = true; s.layer = None; s.show.clear(); s.input.clear(); s.out.clear(); s.held.clear(); } k.cv.notify_all(); OPEN.lock().unwrap().1.remove(&a.j(0)); Ok(0) }),
];
pub use audio::TRACK;
