//! Экран: складывает окна приложения в один кадр. Для проверок умеет писать кадры в PNG и нажимать по сценарию.
use crate::{gfx::{sampling, Layer}, natives::android::{os, view}};
use skia_safe::*;
use std::{collections::BTreeMap, sync::{atomic::{AtomicBool, Ordering::SeqCst}, Arc, Condvar, Mutex}, time::{Duration, Instant}};

/// `at` — само окно (по нему касания), `pic` — угол картинки: вокруг окна бывает поле под тень.
pub struct Win { pub layer: Arc<Layer>, pub z: i64, pub shown: bool, pub at: (i32, i32, i32, i32), pub kind: i32, pub flags: i32, pub dim: f32, pub pic: (i32, i32) }
#[derive(Default)]
struct State { wins: BTreeMap<i32, Win>, gen: u64, touch: Option<(i32, i64)> }
static S: Mutex<State> = Mutex::new(State { wins: BTreeMap::new(), gen: 0, touch: None });
static CV: Condvar = Condvar::new();

pub fn changed() { S.lock().unwrap().gen += 1; CV.notify_all(); crate::window::draw(); }
pub fn window(id: i32, w: Option<Win>) { static FIRST: std::sync::Once = std::sync::Once::new(); if w.as_ref().is_some_and(|w| w.shown) { FIRST.call_once(|| crate::host::say(serde_json::json!({"e": "ready"}))); } { let mut s = S.lock().unwrap(); match w { Some(w) => { s.wins.insert(id, w); } None => { s.wins.remove(&id); } } } changed(); }
/// Снизу вверх: окна приложения по высоте (`Wm.height`), тосты и системные — выше.
fn order(s: &State) -> Vec<(i32, &Win)> { let mut v: Vec<_> = s.wins.iter().filter(|w| w.1.shown).map(|(i, w)| (*i, w)).collect(); v.sort_by_key(|(i, w)| (w.kind >= 2000, w.z, *i)); v }
/// Нарисовать все окна.
pub fn compose(c: &Canvas, w: i32, h: i32) { compose_with(c, w, h, &mut |c, l, at, s| { if let Some(i) = l.image() { c.draw_image_with_sampling_options(&i, at, s, None); } }) }
/// `gpu` рисует поверхность, чей кадр лежит в видеокарте.
pub fn compose_with(c: &Canvas, w: i32, h: i32, gpu: &mut dyn FnMut(&Canvas, &Layer, (f32, f32), SamplingOptions)) {
    let v: Vec<_> = { let s = S.lock().unwrap(); order(&s).into_iter().map(|(_, w)| (w.layer.clone(), w.pic, w.flags, w.dim)).collect() };
    // уменьшаем больше чем вдвое — с промежуточными размерами, иначе мелкий текст рябит; на процессоре они дороги
    let k = c.local_to_device_as_3x3().scale_x(); let smooth = if k == 1. { sampling(false) } else { SamplingOptions::new(FilterMode::Linear, if k < 0.5 || crate::gpu::on() { MipmapMode::Linear } else { MipmapMode::None }) };
    fn tree(c: &Canvas, l: &Arc<Layer>, below: bool, f: &mut dyn FnMut(&Canvas, &Arc<Layer>, bool)) {
        let mut k: Vec<_> = l.kids.lock().unwrap().iter().map(|k| (k.geo.lock().unwrap().z, k.clone())).filter(|k| (k.0 < 0) == below).collect(); k.sort_by_key(|k| k.0);
        for (_, k) in k {
            let n = c.save(); let hidden = { let g = k.geo.lock().unwrap(); let [a, b, d, e] = g.m; c.translate(g.at); c.concat(&Matrix::new_all(a, d, 0., b, e, 0., 0., 0., 1.)); if let Some(r) = &g.crop { c.clip_irect(r, None); } if g.alpha < 1. { c.save_layer_alpha_f(None, g.alpha); } g.hidden };
            if !hidden { tree(c, &k, true, f); f(c, &k, true); tree(c, &k, false, f); } c.restore_to_count(n);
        }
    }
    for (l, at, flags, dim) in v {
        if flags & 2 != 0 && dim > 0. { let mut p = Paint::default(); p.set_color(Color::from_argb((dim * 255.) as u8, 0, 0, 0)); c.draw_rect(Rect::from_iwh(w, h), &p); }
        let at = (at.0 as f32, at.1 as f32);
        let mut one = |c: &Canvas, l: &Arc<Layer>, kid: bool| {
            let (i, card, size) = { let s = l.s.lock().unwrap(); (s.shown.clone(), s.gpu, (s.w as f32, s.h as f32)) }; if card { return gpu(c, l, (0., 0.), smooth) } let Some(i) = i else { return };
            if kid && (i.width() as f32, i.height() as f32) != size { c.draw_image_rect_with_sampling_options(&i, None, Rect::from_wh(size.0, size.1), sampling(true), &Paint::default()); } else { c.draw_image_with_sampling_options(&i, (0., 0.), smooth, None); }
        };
        c.save(); c.translate(at); tree(c, &l, true, &mut one); one(c, &l, false); tree(c, &l, false, &mut one); c.restore();
    }
}
/// Верхнее окно под точкой. Окно, не отдающее касания соседям, забирает и всё вокруг себя.
fn under(x: f32, y: f32) -> Option<(i32, (f32, f32))> {
    let s = S.lock().unwrap();
    order(&s).into_iter().rev().find(|(_, w)| {
        if w.flags & 0x10 != 0 { return false; }
        let (l, t, r, b) = w.at;
        (x as i32) >= l && (x as i32) < r && (y as i32) >= t && (y as i32) < b || w.flags & 0x20 == 0 && w.flags & 8 == 0
    }).map(|(i, w)| (i, (w.at.0 as f32, w.at.1 as f32)))
}
/// Окна выше тронутого, просившие сообщать о касаниях мимо (`FLAG_WATCH_OUTSIDE_TOUCH`): по ним закрываются подсказки и меню.
fn beside(top: i32) -> Vec<(i32, (f32, f32))> { let s = S.lock().unwrap(); order(&s).into_iter().rev().take_while(|w| w.0 != top).filter(|w| w.1.flags & 0x40000 != 0).map(|(i, w)| (i, (w.at.0 as f32, w.at.1 as f32))).collect() }
/// Отладка: окна сверху вниз.
pub fn list() -> String { let s = S.lock().unwrap(); order(&s).into_iter().rev().map(|(i, w)| format!("  окно {i} «{}» вид {} флаги {:x} место {:?} затемнение {} кадров {}", w.layer.name, w.kind, w.flags, w.at, w.dim, w.layer.s.lock().unwrap().frames)).collect::<Vec<_>>().join("\n") }
/// Мышь как палец: 0 — нажали, 1 — отпустили, 2 — ведут.
pub fn pointer(action: i32, x: f32, y: f32) {
    if action == 0 { back() }
    let held = S.lock().unwrap().touch;
    let (win, down) = match (action, held) { (0, _) => { let Some((w, _)) = under(x, y) else { return }; let d = os::now_nanos() as i64; for (i, at) in beside(w) { view::touch(i, 4, x, y, at, d) } S.lock().unwrap().touch = Some((w, d)); (w, d) } (_, Some(h)) => h, _ => return };
    let at = S.lock().unwrap().wins.get(&win).map_or((0., 0.), |w| (w.at.0 as f32, w.at.1 as f32));
    if action == 1 { S.lock().unwrap().touch = None; }
    view::touch(win, action, x, y, at, down);
}
/// Окно, которому идут клавиши.
fn focused() -> Option<i32> { let s = S.lock().unwrap(); order(&s).into_iter().rev().find(|(_, w)| w.flags & 8 == 0).map(|w| w.0) }
static AWAY: AtomicBool = AtomicBool::new(false);
/// Ссылка ушла наружу: приложение на паузе, пока его окно снова не тронут.
pub fn away() { AWAY.store(true, SeqCst) }
pub fn back() { if AWAY.swap(false, SeqCst) { on_main(|t| { let m = crate::jmethod!(t, "Ldroid/Host;", "back", "()V"); t.call(m, &[]).map(|_| ()) }); } }
pub fn key(action: i32, code: i32, meta: i32) { back();  if let Some(w) = focused() { view::key(w, action, code, meta); } }
pub fn typed(s: &str) { if let Some(w) = focused() { view::typed(w, s.to_string()); } }
/// Колесо мыши над точкой.
pub fn wheel(x: f32, y: f32, scroll: (f32, f32)) { if let Some((w, at)) = under(x, y) { view::wheel(w, x, y, at, scroll); } }
/// Выполнить на главном потоке приложения. false — окон ещё нет.
pub fn on_main(f: impl FnOnce(&mut crate::thread::Thread) -> crate::thread::R<()> + Send + 'static) -> bool { let w = { let s = S.lock().unwrap(); order(&s).first().map(|x| x.0) }; w.is_some_and(|w| view::post(w, f)) }
/// Видеокарта пропала вместе с кадрами: пусть приложение нарисует всё заново.
pub fn repaint() { on_main(|t| { let m = crate::jmethod!(t, "Ldroid/Host;", "repaint", "()V"); t.call(m, &[]).map(|_| ()) }); }
/// Приложение закрывают: пусть всё сохранит. false — окон ещё нет.
pub fn close() -> bool { on_main(|t| { let m = crate::jmethod!(t, "Ldroid/Host;", "close", "()V"); t.call(m, &[]).map(|_| ()) }) }
/// Тёмный ли сейчас экран (в среднем).
pub fn dark(w: i32, h: i32) -> bool {
    let k = 32. / w as f32; let (sw, sh) = (32, (h as f32 * k) as i32); let Some(mut s) = surfaces::raster_n32_premul((sw, sh)) else { return false }; s.canvas().clear(Color::BLACK); s.canvas().scale((k, k)); compose(s.canvas(), w, h);
    let i = ImageInfo::new((sw, sh), ColorType::Gray8, AlphaType::Opaque, None); let mut px = vec![0u8; (sw * sh) as usize]; if !s.read_pixels(&i, &mut px, sw as usize, (0, 0)) { return false }
    px.iter().map(|&x| x as u64).sum::<u64>() / (px.len() as u64) < 100
}
pub fn png(w: i32, h: i32) -> Option<Data> { let mut s = surfaces::raster_n32_premul((w, h))?; s.canvas().clear(Color::BLACK); compose(s.canvas(), w, h); s.image_snapshot().encode(None, EncodedImageFormat::PNG, None) }

/// `WR_SHOT=папка` — кадр после каждой паузы; `WR_TAP="1500:tap 360 700;3000:swipe 300 900 300 200;5000:key 4;6000:text привет"` — действия по времени (мс).
pub fn test_mode(w: i32, h: i32) {
    if let Ok(dir) = std::env::var("WR_SHOT") {
        let _ = std::fs::create_dir_all(&dir);
        std::thread::spawn(move || {
            let (mut seen, mut n) = (0, 0);
            loop {
                let mut s = S.lock().unwrap();
                while s.gen == seen { s = CV.wait(s).unwrap(); }
                loop { let g = s.gen; let (x, t) = CV.wait_timeout(s, Duration::from_millis(120)).unwrap(); s = x; if t.timed_out() && s.gen == g { break; } }
                seen = s.gen;
                drop(s);
                n += 1;
                if let Some(d) = png(w, h) { let _ = std::fs::write(format!("{dir}/{n:03}.png"), d.as_bytes()); }
            }
        });
    }
    // `WR_REC=папка` — запись: 25 кадров в секунду, имя файла — миллисекунды от начала
    if let Ok(dir) = std::env::var("WR_REC") {
        let _ = std::fs::create_dir_all(&dir); let (tx, rx) = std::sync::mpsc::channel::<(u128, Image)>();
        std::thread::spawn(move || for (t, i) in rx { if let Some(d) = i.encode(None, EncodedImageFormat::PNG, None) { let _ = std::fs::write(format!("{dir}/{t:06}.png"), d.as_bytes()); } });
        std::thread::spawn(move || { let start = Instant::now(); let mut n = 0; loop { n += 1; std::thread::sleep((start + Duration::from_millis(40 * n)).saturating_duration_since(Instant::now())); let Some(mut s) = surfaces::raster_n32_premul((w, h)) else { return }; s.canvas().clear(Color::BLACK); let t = start.elapsed().as_millis(); compose(s.canvas(), w, h); if tx.send((t, s.image_snapshot())).is_err() { return } } });
    }
    if let Ok(plan) = std::env::var("WR_TAP") {
        std::thread::spawn(move || {
            // `@файл` — живое управление: каждая новая строка файла — действие (`shot имя.png` — снимок рядом с файлом)
            if let Some(f) = plan.strip_prefix('@') {
                let mut at = 0;
                loop {
                    std::thread::sleep(Duration::from_millis(40)); let b = std::fs::read(f).unwrap_or_default(); let Some(end) = b.get(at..).and_then(|b| b.iter().rposition(|&c| c == b'\n')) else { continue };
                    for l in String::from_utf8_lossy(&b[at..at + end]).lines() {
                        if let Some(n) = l.strip_prefix("shot ") { if let Some(d) = png(w, h) { let _ = std::fs::write(std::path::Path::new(f).with_file_name(n.trim()), d.as_bytes()); } }
                        else if let Some(ms) = l.strip_prefix("wait ") { std::thread::sleep(Duration::from_millis(ms.trim().parse().unwrap_or(0))); } else if l.trim() == "stacks" { crate::prof::stacks() } else { act(l) }
                    }
                    at += end + 1;
                }
            }
            let start = Instant::now();
            for step in plan.split(';') {
                let Some((at, what)) = step.trim().split_once(':') else { continue };
                std::thread::sleep((start + Duration::from_millis(at.parse().unwrap_or(0))).saturating_duration_since(Instant::now()));
                act(what);
            }
        });
    }
}
fn act(what: &str) {
    let v: Vec<&str> = what.split_whitespace().collect();
    let f = |i: usize| v.get(i).and_then(|x| x.parse::<f32>().ok()).unwrap_or(0.);
    match v.first() {
        Some(&"tap") => { pointer(0, f(1), f(2)); std::thread::sleep(Duration::from_millis(60)); pointer(1, f(1), f(2)); }
        // как мышь: движение каждую миллисекунду
        Some(&"drag") => { pointer(0, f(1), f(2)); for i in 1..=400 { std::thread::sleep(Duration::from_millis(1)); let k = i as f32 / 400.; pointer(2, f(1) + (f(3) - f(1)) * k, f(2) + (f(4) - f(2)) * k); } pointer(1, f(3), f(4)); }
        Some(&"swipe") => { pointer(0, f(1), f(2)); for i in 1..=12 { std::thread::sleep(Duration::from_millis(16)); let k = i as f32 / 12.; pointer(2, f(1) + (f(3) - f(1)) * k, f(2) + (f(4) - f(2)) * k); } pointer(1, f(3), f(4)); }
        Some(&"key") => { key(0, f(1) as i32, 0); key(1, f(1) as i32, 0); }
        Some(&"wheel") => wheel(f(1), f(2), (f(3), f(4))), Some(&"close") => { if !close() { crate::vm::exit(0) } }
        Some(&"text") => typed(what.trim().split_once(' ').map_or("", |x| x.1)),
        _ => {}
    }
}
