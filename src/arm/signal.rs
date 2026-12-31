//! Сигналы и таймеры. Обработчик приложения выполняется в том потоке, которому сигнал послан, на ближайшем системном вызове.
use super::Guest;
use crate::posix::*;
use std::{collections::HashMap, sync::{atomic::{AtomicU32, Ordering::*}, Condvar, Mutex, Once}, time::{Duration, Instant}};

/// Действия на сигналы: обработчик, флаги, возврат, маска.
pub static ACTIONS: Mutex<[[u64; 4]; 65]> = Mutex::new([[0; 4]; 65]);
#[derive(Clone, Copy, Debug)]
pub struct Sig { pub no: i32, pub code: i32, pub from: u32, pub extra: i32, pub value: u64 }
static MAIL: Mutex<Option<HashMap<u32, Vec<Sig>>>> = Mutex::new(None);
static CAME: Condvar = Condvar::new();
/// Сколько сигналов ждут: чтобы обычный вызов не брал замок.
static WAITING: AtomicU32 = AtomicU32::new(0);

fn bit(s: i32) -> u64 { 1 << (s - 1) }
pub fn send(tid: u32, s: Sig) { MAIL.lock().unwrap().get_or_insert_with(HashMap::new).entry(tid).or_default().push(s); WAITING.fetch_add(1, SeqCst); CAME.notify_all(); }
fn take(m: &mut Option<HashMap<u32, Vec<Sig>>>, tid: u32, set: u64) -> Option<Sig> { let v = m.as_mut()?.get_mut(&tid)?; let k = v.iter().position(|s| set & bit(s.no) != 0)?; WAITING.fetch_sub(1, SeqCst); Some(v.remove(k)) }
/// Поток закончился — его сигналы никому не нужны.
pub fn forget(tid: u32) { if let Some(v) = MAIL.lock().unwrap().as_mut().and_then(|m| m.remove(&tid)) { WAITING.fetch_sub(v.len() as u32, SeqCst); } }

/// sigwait(): ждать один из сигналов.
pub fn wait(tid: u32, set: u64, for_: Option<Duration>) -> E<Sig> {
    let end = for_.map(|d| Instant::now() + d); let mut m = MAIL.lock().unwrap();
    loop {
        if let Some(s) = take(&mut m, tid, set) { return Ok(s) }
        m = match end { None => CAME.wait(m).unwrap(), Some(e) => { let l = e.saturating_duration_since(Instant::now()); if l.is_zero() { return Err(EAGAIN) } CAME.wait_timeout(m, l).unwrap().0 } };
    }
}
pub fn info(a: u64, s: &Sig) { unsafe { std::ptr::write_bytes(a as *mut u8, 0, 128); let p = a as *mut i32; *p = s.no; *p.add(2) = s.code; *p.add(4) = s.from as i32; *p.add(5) = s.extra; *(p.add(6) as *mut u64) = s.value; } }

/// Доставить то, что пришло и не закрыто маской.
pub fn deliver(g: &mut Guest) {
    if WAITING.load(Relaxed) == 0 { return }
    loop { let Some(s) = take(&mut MAIL.lock().unwrap(), g.tid, !g.mask) else { return }; handle(g, s, 0); }
}
pub fn handle(g: &mut Guest, s: Sig, fault: u64) {
    let h = ACTIONS.lock().unwrap()[s.no as usize];
    match h[0] {
        1 => return, 0 if matches!(s.no, 17 | 18 | 23 | 28) => return,
        0 => { eprintln!("нативный код: сигнал {}\n{}", s.no, super::where_am_i(g)); crate::vm::exit(128 + s.no) } _ => {}
    }
    if h[1] & 0x80000000 != 0 { ACTIONS.lock().unwrap()[s.no as usize][0] = 0; }
    // ucontext: стек и маска, затем адрес, регистры, sp, pc, флаги и пустой список расширений
    let mut c = vec![0u64; 600]; let u = (c.as_mut_ptr() as u64).next_multiple_of(16); let mut i = [0u64; 16]; info(i.as_mut_ptr() as u64, &s); let w = |o: u64, v: u64| unsafe { *((u + o) as *mut u64) = v }; let r = |o: u64| unsafe { *((u + o) as *const u64) };
    for k in 0..3 { w(16 + k * 8, g.altstack[k as usize]); } w(40, g.mask); w(176, fault); for k in 0..32 { w(184 + k * 8, g.cpu.x[k as usize]); } w(440, g.cpu.pc); w(448, g.cpu.arm_flags() as u64);
    if s.no == 11 || s.no == 7 { i[2] = fault; }
    let mask = g.mask; g.mask |= h[3] | if h[1] & 0x40000000 == 0 { bit(s.no) } else { 0 };
    let sp = g.cpu.x[31]; if h[1] & 0x08000000 != 0 && g.altstack[2] != 0 && !(g.altstack[0]..g.altstack[0] + g.altstack[2]).contains(&sp) { g.cpu.x[31] = (g.altstack[0] + g.altstack[2]) & !15; } else { g.cpu.x[31] = (sp - 256) & !15; }
    let keep = g.cpu.clone(); g.call(h[0], &[s.no as u64, i.as_ptr() as u64, u], &[], &[]); g.cpu = keep;
    g.mask = mask; for k in 0..32 { g.cpu.x[k as usize] = r(184 + k * 8); } g.cpu.pc = r(440); g.cpu.nzcv = super::cpu::flags(r(448) as u32 >> 28);
}

// ---- timer_create ----
struct Timer { id: i32, tid: u32, no: i32, value: u64, next: Option<Instant>, every: Duration }
static TIMERS: Mutex<(i32, Vec<Timer>)> = Mutex::new((0, vec![])); static CHANGED: Condvar = Condvar::new();
fn ticking() {
    let mut t = TIMERS.lock().unwrap();
    loop {
        let now = Instant::now(); let mut near = None::<Instant>;
        for x in t.1.iter_mut() {
            if x.next.is_some_and(|n| n <= now) { send(x.tid, Sig { no: x.no, code: -2, from: x.id as u32, extra: 0, value: x.value }); x.next = if x.every.is_zero() { None } else { Some(now + x.every) }; }
            if let Some(n) = x.next { near = Some(near.map_or(n, |o| o.min(n))); }
        }
        t = match near { Some(n) => CHANGED.wait_timeout(t, n.saturating_duration_since(now)).unwrap().0, None => CHANGED.wait(t).unwrap() };
    }
}
/// kind: 0 — послать потоку, 4 — указанному потоку, 1 — ничего.
pub fn timer_new(tid: u32, no: i32, kind: i32, value: Option<u64>) -> i32 {
    static RUN: Once = Once::new(); RUN.call_once(|| { let _ = std::thread::Builder::new().name("timers".into()).stack_size(1 << 17).spawn(ticking); });
    let mut t = TIMERS.lock().unwrap(); let id = t.0; t.0 += 1; let _ = kind; t.1.push(Timer { id, tid, no, value: value.unwrap_or(id as u64), next: None, every: Duration::ZERO }); id
}
pub fn timer_set(id: i32, first: Option<Instant>, every: Duration) -> E<(Duration, Duration)> { let mut t = TIMERS.lock().unwrap(); let x = t.1.iter_mut().find(|x| x.id == id).ok_or(EINVAL)?; let old = (x.every, x.next.map_or(Duration::ZERO, |n| n.saturating_duration_since(Instant::now()))); x.next = first; x.every = every; CHANGED.notify_all(); Ok(old) }
pub fn timer_get(id: i32) -> E<(Duration, Duration)> { let t = TIMERS.lock().unwrap(); let x = t.1.iter().find(|x| x.id == id).ok_or(EINVAL)?; Ok((x.every, x.next.map_or(Duration::ZERO, |n| n.saturating_duration_since(Instant::now())))) }
pub fn timer_end(id: i32) -> E<()> { let mut t = TIMERS.lock().unwrap(); let n = t.1.len(); t.1.retain(|x| x.id != id); if t.1.len() == n { Err(EINVAL) } else { Ok(()) } }
