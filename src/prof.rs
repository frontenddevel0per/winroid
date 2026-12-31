//! Куда уходит время медленных кадров. Работает вместе со счётчиком кадров (F8): раз в миллисекунду просит главный поток приложения
//! записать, что он выполняет, и, если были кадры дольше 25 мс, раз в 5 секунд печатает сводку. Только имена методов: данных в них нет.
use crate::{class::Method, fps, gc, thread::{Thread, WAKE}};
use std::{collections::{HashMap, HashSet}, sync::{atomic::{AtomicBool, AtomicU32, Ordering::*}, Mutex}, time::{Duration, Instant}};

static MAIN: AtomicU32 = AtomicU32::new(0);
/// Кадр, который ещё делается: войдёт в сводку, только если окажется медленным, — иначе сотни быстрых кадров заслоняют рывки.
#[derive(Default)]
struct Cur { own: HashMap<usize, f32>, all: HashMap<usize, f32>, busy: f32 }
struct Sum { since: Instant, last: Instant, gc: (u64, u64), cur: Cur, own: HashMap<usize, f32>, all: HashMap<usize, f32>, who: HashMap<String, u32>, busy: f32, frames: Vec<f32>, gpu: [Vec<f32>; 3], pauses: Vec<String> }
static S: Mutex<Option<Sum>> = Mutex::new(None);
fn fresh() -> Sum { let n = Instant::now(); Sum { since: n, last: n, gc: (gc::COUNT.load(Relaxed), gc::NANOS.load(Relaxed)), cur: Cur::default(), own: HashMap::new(), all: HashMap::new(), who: HashMap::new(), busy: 0., frames: vec![], gpu: Default::default(), pauses: vec![] } }

/// Главный поток приложения — тот, что получает такты кадров.
pub fn main_is(id: u32) {
    if MAIN.swap(id, Relaxed) != id || S.lock().unwrap().is_none() { *S.lock().unwrap() = Some(fresh()); }
    static ON: AtomicBool = AtomicBool::new(false); if ON.swap(true, SeqCst) { return }
    std::thread::spawn(|| { while fps::on() { std::thread::sleep(Duration::from_millis(1)); WAKE.fetch_or(2, Relaxed); } WAKE.fetch_and(!2, Relaxed); *S.lock().unwrap() = None; ON.store(false, SeqCst); });
}
#[inline(always)]
pub fn due(t: &Thread) -> bool { WAKE.load(Relaxed) & 2 != 0 && t.id == MAIN.load(Relaxed) }
/// Главный поток проснулся: ожидание работой не считаем.
pub fn awake(t: &Thread) { if fps::on() && t.id == MAIN.load(Relaxed) { if let Some(s) = S.lock().unwrap().as_mut() { s.last = Instant::now(); } } }
/// Записать, где мы (верхний кадр — выполняемый метод, в том числе нативный).
#[cold]
pub fn sample(t: &Thread) {
    if t.id != MAIN.load(Relaxed) { return }
    WAKE.fetch_and(!2, Relaxed); let mut g = S.lock().unwrap(); let Some(s) = g.as_mut() else { return };
    let now = Instant::now(); let d = (now - s.last).as_secs_f32() * 1000.; s.last = now; s.busy += d; s.cur.busy += d;
    let mut seen = HashSet::new(); let mut first = true; let mut f = t.frame;
    let mut put = |m: &'static Method| { let k = m as *const Method as usize; if std::mem::take(&mut first) { *s.cur.own.entry(k).or_default() += d; } if seen.insert(k) { *s.cur.all.entry(k).or_default() += d; } };
    while !f.is_null() { let x = unsafe { &*f }; put(x.method); f = x.prev; }
}
/// Главный поток отдал кадр. Рывок — если работы на него ушло больше 12 мс.
pub fn framed() {
    let mut g = S.lock().unwrap(); let Some(s) = g.as_mut() else { return }; let c = std::mem::take(&mut s.cur); s.frames.push(c.busy); if c.busy < 12. { return }
    for (k, d) in c.own { *s.own.entry(k).or_default() += d } for (k, d) in c.all { *s.all.entry(k).or_default() += d }
}
/// Рисование видеокартой, мс: ждали потока, записывали команды, отдавали их драйверу.
pub fn gpu(v: [f32; 3]) { if let Some(s) = S.lock().unwrap().as_mut() { for (a, x) in s.gpu.iter_mut().zip(v) { a.push(x) } } }
/// Из чего сложилась долгая сборка мусора.
pub fn pause(v: String) { if let Some(s) = S.lock().unwrap().as_mut() { s.pauses.push(v) } }
/// Кто попросил собрать мусор.
pub fn asked(t: &Thread) {
    if !fps::on() { return } let mut v = vec![]; let mut f = t.frame; while !f.is_null() && v.len() < 7 { let x = unsafe { &*f }; v.push(x.method.full()); f = x.prev; }
    if let Some(s) = S.lock().unwrap().as_mut() { *s.who.entry(v.join(" < ")).or_default() += 1; }
}
/// Раз в 5 секунд, `slow` — сколько было медленных кадров.
pub fn report(slow: &mut Vec<f32>) {
    let mut g = S.lock().unwrap(); let Some(s) = g.as_mut() else { return }; if s.since.elapsed() < Duration::from_secs(5) { return }
    let s = std::mem::replace(s, fresh()); let v = std::mem::take(slow); drop(g); if v.is_empty() { return }
    let top = |m: &HashMap<usize, f32>, n: usize| { let mut v: Vec<_> = m.iter().map(|(k, x)| (*x, *k)).collect(); v.sort_by(|a, b| b.0.total_cmp(&a.0)); v.into_iter().take(n).map(|(x, k)| format!("  {x:.0} мс {}", unsafe { &*(k as *const Method) }.full())).collect::<Vec<_>>().join("\n") };
    eprintln!("ПРОФИЛЬ за {:.1} с: медленных кадров {} (худший {:.0} мс), главный поток занят {:.0} мс, сборок мусора {} на {} мс", s.since.elapsed().as_secs_f32(), v.len(), v.iter().fold(0f32, |a, b| a.max(*b)), s.busy, gc::COUNT.load(Relaxed) - s.gc.0, (gc::NANOS.load(Relaxed) - s.gc.1) / 1_000_000);
    let line = |v: &mut Vec<f32>| { v.sort_by(f32::total_cmp); let p = |k: f32| v.get(((v.len().max(1) - 1) as f32 * k) as usize).copied().unwrap_or(0.); format!("{:.1}/{:.1}/{:.1}", p(0.5), p(0.95), p(1.)) };
    let mut s = s; let n = s.frames.len(); let [a, b, c] = &mut s.gpu; eprintln!(" кадров {n}, мс (середина/95%/худший): работа {}; видеокарта ждали {}, запись {}, драйвер {}", line(&mut s.frames), line(a), line(b), line(c));
    for p in s.pauses.iter().take(6) { eprintln!(" {p}"); }
    for (w, n) in &s.who { eprintln!(" сборку просил {n} раз: {w}"); }
    eprintln!(" рывки, само:\n{}\n вместе с вызванным:\n{}", top(&s.own, 25), top(&s.all, 70));
}
/// Имя потока видно в диспетчерах задач и отладчиках.
pub fn name(s: &str) {
    #[cfg(windows)] unsafe { use windows_sys::Win32::System::Threading::*; let w: Vec<u16> = s.encode_utf16().chain([0]).collect(); SetThreadDescription(GetCurrentThread(), w.as_ptr()); }
    #[cfg(not(windows))] let _ = s;
}
/// Отладка (`stacks` в `WR_TAP`): кто из потоков сейчас выполняет код и где — без тех, кто ждёт.
pub fn stacks() {
    eprintln!("ОКНА\n{}\nОЧЕРЕДИ\n{}", crate::screen::list(), crate::natives::android::looper::list());
    std::thread::spawn(|| {
        let t = Thread::attach(); let mut out: Vec<(u32, Vec<&'static Method>)> = vec![];
        t.stop_world(|_| for s in crate::thread::threads() {
            let p = s.thread.load(Relaxed) as *const Thread; if p.is_null() { continue } let mut v = vec![]; let mut f = unsafe { (*p).frame };
            while !f.is_null() && v.len() < 14 { let x = unsafe { &*f }; v.push(x.method); f = x.prev; } if !v.is_empty() { out.push((s.id, v)) }
        });
        for (id, v) in out { let top = v[0].full(); if id != MAIN.load(Relaxed) && id != 1 && ["socketRead0", "ObserverThread", "runHeapTasks", "->park", "->wait", "nativePollOnce", "->sleep"].iter().any(|k| top.contains(k)) { continue } eprintln!("ПОТОК {id}: {}", v.iter().map(|m| m.full()).collect::<Vec<_>>().join(" < ")); }
        t.detach();
    });
}
