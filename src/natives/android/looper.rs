//! Очередь сообщений потока: MessageQueue и всё, что в телефоне приходит через Looper (кадры, касания).
use super::*;
use crate::{jmethod, net};
use std::sync::{atomic::AtomicBool, Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

type Job = Box<dyn FnOnce(&mut Thread) -> R<()> + Send>;
#[derive(Default)]
struct State { woken: bool, polling: bool, fds: Vec<(i32, i32)>, jobs: Vec<(Instant, Job)> }
pub struct Looper { s: Mutex<State>, cv: Condvar, stop: AtomicBool, #[cfg(windows)] alarm: Option<crate::os::Alarm> }
thread_local! { static MINE: std::cell::RefCell<Option<Arc<Looper>>> = const { std::cell::RefCell::new(None) }; }

static ALL: Mutex<Vec<std::sync::Weak<Looper>>> = Mutex::new(Vec::new());
/// Отладка: очереди, где есть отложенные дела или опрос файлов.
pub fn list() -> String {
    let now = Instant::now();
    ALL.lock().unwrap().iter().enumerate().filter_map(|(i, l)| { let l = l.upgrade()?; let s = l.s.lock().unwrap(); (i == 0 || !s.jobs.is_empty()).then(|| format!("  {i}: спит {} разбудить {} стоп {} файлы {:?} дела {:?}", s.polling, s.woken, l.stop.load(SeqCst), s.fds, s.jobs.iter().map(|j| if j.0 > now { (j.0 - now).as_millis() as i64 } else { -((now - j.0).as_millis() as i64) }).collect::<Vec<_>>())) }).collect::<Vec<_>>().join("\n")
}
impl Looper {
    pub fn mine() -> Arc<Looper> { MINE.with(|m| m.borrow_mut().get_or_insert_with(|| { let l = Arc::new(Looper { s: Mutex::default(), cv: Condvar::new(), stop: AtomicBool::new(false), #[cfg(windows)] alarm: crate::os::Alarm::new() }); let mut a = ALL.lock().unwrap(); a.retain(|x| x.strong_count() > 0); a.push(Arc::downgrade(&l)); l }).clone()) }
    pub fn wake(&self) {
        let fds = { let mut s = self.s.lock().unwrap(); s.woken = true; self.stop.store(true, SeqCst); !s.fds.is_empty() };
        self.cv.notify_all();
        #[cfg(windows)]
        if let Some(a) = &self.alarm { a.ring(); }
        if fds { net::changed(); }
    }
    /// Выполнить на потоке этой очереди не раньше указанного времени.
    pub fn post(&self, at: Instant, f: impl FnOnce(&mut Thread) -> R<()> + Send + 'static) {
        let fds = { let mut s = self.s.lock().unwrap(); s.jobs.push((at, Box::new(f))); self.stop.store(true, SeqCst); !s.fds.is_empty() };
        self.cv.notify_all();
        #[cfg(windows)]
        if let Some(a) = &self.alarm { a.ring(); }
        if fds { net::changed(); }
    }
    fn due(s: &mut State) -> Option<Job> {
        let now = Instant::now();
        let i = s.jobs.iter().enumerate().filter(|x| x.1 .0 <= now).min_by_key(|x| x.1 .0)?.0;
        Some(s.jobs.remove(i).1)
    }
}

fn poll(t: &mut Thread, queue: Ref, l: &Looper, ms: i32) -> R<()> {
    let end = (ms >= 0).then(|| Instant::now() + Duration::from_millis(ms as u64));
    loop {
        let (job, fds, until) = {
            let mut s = t.lock(&l.s);
            l.stop.store(false, SeqCst);
            if std::mem::take(&mut s.woken) { return Ok(()); }
            let next = s.jobs.iter().map(|j| j.0).min();
            (Looper::due(&mut s), s.fds.clone(), match (end, next) { (Some(a), Some(b)) => Some(a.min(b)), (a, b) => a.or(b) })
        };
        if let Some(j) = job { return j(t); }
        if end.is_some_and(|e| e <= Instant::now()) && fds.is_empty() { return Ok(()); }
        if fds.is_empty() {
            t.safe(|| {
                let mut s = l.s.lock().unwrap();
                s.polling = true;
                while !l.stop.load(SeqCst) {
                    match until {
                        None => s = l.cv.wait(s).unwrap(),
                        Some(u) => {
                            let now = Instant::now(); if now >= u { break; }
                            // до кадра ждём точно; далёкие сроки точности не требуют
                            #[cfg(windows)]
                            if let (Some(a), true) = (&l.alarm, u - now < Duration::from_millis(50)) { drop(s); let ok = a.wait(u - now); s = l.s.lock().unwrap(); if ok { continue } }
                            s = l.cv.wait_timeout(s, u - now).unwrap().0;
                        }
                    }
                }
                s.polling = false;
            });
            crate::prof::awake(t);
            continue;
        }
        let mut out = vec![0; fds.len()];
        let ms = until.map_or(-1, |u| u.saturating_duration_since(Instant::now()).as_micros().div_ceil(1000) as i32);
        // события очереди: INPUT 1, OUTPUT 2, ERROR 4; у poll: 1, 4, 8, 16
        let want: Vec<_> = fds.iter().map(|&(fd, e)| (fd, (e & 1) | (e & 2) << 1)).collect();
        let _ = t.safe(|| net::poll(&want, &mut out, ms, &l.stop)); crate::prof::awake(t);
        let mut any = false;
        for (&(fd, _), &r) in fds.iter().zip(&out) {
            if r == 0 { continue; }
            any = true;
            let ev = (r & 1) | (r & 4) >> 1 | if r & 0x18 != 0 { 4 } else { 0 };
            let m = jmethod!(t, "Landroid/os/MessageQueue;", "dispatchEvents", "(II)I");
            let left = t.call(m, &[queue, fd as u32, ev as u32])? as i32;
            let mut s = t.lock(&l.s);
            if left == 0 { s.fds.retain(|x| x.0 != fd); } else if let Some(x) = s.fds.iter_mut().find(|x| x.0 == fd) { x.1 = left; }
        }
        if any || end.is_some_and(|e| e <= Instant::now()) { return Ok(()); }
    }
}
fn looper(a: A, i: usize) -> &'static Looper { unsafe { &*(a.j(i) as usize as *const Looper) } }

pub static TABLE: Table = &[
    ("Landroid/os/MessageQueue;->nativeInit()J", |_, _| Ok(Arc::into_raw(Looper::mine()) as u64)),
    ("Landroid/os/MessageQueue;->nativeDestroy(J)V", |_, a| { drop(unsafe { Arc::from_raw(looper(a, 0)) }); Ok(0) }),
    ("Landroid/os/MessageQueue;->nativePollOnce(JI)V", |t, a| { poll(t, a.r(0), looper(a, 1), a.i(3))?; Ok(0) }),
    ("Landroid/os/MessageQueue;->nativeWake(J)V", |_, a| { looper(a, 0).wake(); Ok(0) }),
    ("Landroid/os/MessageQueue;->nativeIsPolling(J)Z", |_, a| Ok(looper(a, 0).s.lock().unwrap().polling as u64)),
    ("Landroid/os/MessageQueue;->nativeSetFileDescriptorEvents(JII)V", |_, a| {
        let (l, fd, ev) = (looper(a, 0), a.i(2), a.i(3));
        { let mut s = l.s.lock().unwrap(); s.fds.retain(|x| x.0 != fd); if ev != 0 { s.fds.push((fd, ev)); } l.stop.store(true, SeqCst); }
        l.cv.notify_all();
        net::changed();
        Ok(0)
    }),
];
