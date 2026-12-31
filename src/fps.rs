//! Счётчик кадров: F8 в окне (в заголовке) или `WR_FPS=1` (ещё и строкой в stderr). Считаем, только пока картинка движется:
//! стоящий экран не перерисовывается, и «0 к/с» на нём ни о чём не говорит. `WR_HZ=1000` снимает ограничение в 60 кадров — для замера.
use std::{sync::{atomic::{AtomicBool, AtomicU64, Ordering::*}, Mutex, OnceLock}, time::{Duration, Instant}};

pub static ON: AtomicBool = AtomicBool::new(false);
static START: Mutex<Option<Instant>> = Mutex::new(None);
#[derive(Default)]
struct Run { first: Option<Instant>, last: Option<Instant>, shown: u32, work: Vec<f32>, draw: Vec<f32>, paint: Vec<f32> }
static R: Mutex<Run> = Mutex::new(Run { first: None, last: None, shown: 0, work: vec![], draw: vec![], paint: vec![] });

pub fn on() -> bool { ON.load(Relaxed) }
/// Наносекунд между кадрами: как часто обновляется монитор, если рисует видеокарта; процессору хватает и 60 раз в секунду.
static TICK: AtomicU64 = AtomicU64::new(16_666_667);
pub fn tick() -> u64 { static T: OnceLock<Option<u64>> = OnceLock::new(); T.get_or_init(|| std::env::var("WR_HZ").ok().and_then(|v| v.parse::<u64>().ok()).filter(|h| (1..=2000).contains(h)).map(|h| 1_000_000_000 / h)).unwrap_or_else(|| if crate::gpu::on() { TICK.load(Relaxed) } else { 16_666_667 }) }
/// Частота монитора, тысячных герца.
pub fn monitor(mhz: u32) { if (30_000..=1_000_000).contains(&mhz) { let n = 1_000_000_000_000 / mhz as u64; if TICK.swap(n, Relaxed) != n { eprintln!("монитор {} Гц", mhz / 1000) } } }
fn ms(t: Instant) -> f32 { t.elapsed().as_secs_f32() * 1000. }
/// Такт кадра пришёл на главный поток: отсюда считаем работу над кадром.
pub fn start(thread: u32) { if on() { crate::prof::main_is(thread); START.lock().unwrap().replace(Instant::now()); } }
/// Приложение рисует кадр: последнее действие после Java и раскладки.
pub fn draw(f: impl FnOnce()) { if !on() { return f() } let t = Instant::now(); f(); let w = START.lock().unwrap().take().map(ms); let mut r = R.lock().unwrap(); r.draw.push(ms(t)); r.work.extend(w); drop(r); crate::prof::framed(); }
fn pick(v: &mut [f32], k: f32) -> f32 { if v.is_empty() { return 0. } v.sort_by(f32::total_cmp); v[((v.len() - 1) as f32 * k).round() as usize] }
/// Кадр показан в окне, перерисовка началась в `t`. Раз в 0,3 с движения — подпись.
pub fn painted(t: Instant) -> Option<String> {
    if !on() { return None }
    let mut r = R.lock().unwrap(); let now = Instant::now();
    static SLOW: Mutex<Vec<f32>> = Mutex::new(vec![]); let gap = r.last.map_or(0., |l| (now - l).as_secs_f32() * 1000.);
    { let mut s = SLOW.lock().unwrap(); if (25. ..400.).contains(&gap) { s.push(gap) } crate::prof::report(&mut s); }
    if r.last.is_none_or(|l| now - l > Duration::from_millis(150)) { *r = Run { first: Some(now), last: Some(now), ..Default::default() }; return None } // картинка стояла — считаем заново
    r.last = Some(now); r.shown += 1; r.paint.push(ms(t));
    let long = now - r.first?; if long < Duration::from_millis(300) { return None }
    let mut r = std::mem::replace(&mut *r, Run { first: Some(now), last: Some(now), ..Default::default() });
    let fps = r.shown as f32 / long.as_secs_f32(); let (w, w95) = (pick(&mut r.work, 0.5), pick(&mut r.work, 0.95));
    if std::env::var_os("WR_FPS").is_some() { eprintln!("FPS {fps:.0} кадров приложения {} работа {w:.1}/{w95:.1}/{:.1} мс (середина/95%/худший) из них рисование {:.1} окно {:.1}", r.work.len(), pick(&mut r.work, 1.), pick(&mut r.draw, 0.5), pick(&mut r.paint, 0.5)); }
    Some(format!("{fps:.0} к/с, кадр {w:.0} мс"))
}
