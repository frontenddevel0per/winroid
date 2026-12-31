//! Сборщик мусора: остановить мир, пометить, освободить. Объекты не двигаются.
//!
//! Куча разбирается точно, стеки — осторожно: всё, что похоже на ссылку, считается ссылкой. Поэтому нативный код
//! на Rust держит ссылки в обычных переменных, а интерпретатору не нужна карта регистров.
use crate::{
    class::*,
    heap::{self, Ref},
    interp,
    thread::*,
};
use std::sync::{atomic::{AtomicU32, AtomicU64, Ordering::*}, Mutex};

/// Ссылки, которые держит сам движок и JNI. Ячейка 0 не используется.
pub static GLOBALS: Mutex<(Vec<Ref>, Vec<u32>)> = Mutex::new((Vec::new(), Vec::new()));
pub fn global(r: Ref) -> u32 {
    let mut g = GLOBALS.lock().unwrap();
    if let Some(i) = g.1.pop() { g.0[i as usize] = r; return i; }
    if g.0.is_empty() { g.0.push(0); }
    g.0.push(r);
    g.0.len() as u32 - 1
}
pub fn global_get(i: u32) -> Ref { GLOBALS.lock().unwrap().0.get(i as usize).copied().unwrap_or(0) }
pub fn global_free(i: u32) {
    let mut g = GLOBALS.lock().unwrap();
    if i != 0 && (i as usize) < g.0.len() && g.0[i as usize] != 0 { g.0[i as usize] = 0; g.1.push(i); }
}
/// Слабые ссылки JNI: после смерти объекта — 0.
pub static WEAK: Mutex<Vec<Ref>> = Mutex::new(Vec::new());

pub static COUNT: AtomicU64 = AtomicU64::new(0);
pub static NANOS: AtomicU64 = AtomicU64::new(0);
/// Больше 0 — мягкие ссылки тоже отпускаем.
static PRESSURE: AtomicU32 = AtomicU32::new(0);

struct RefOff { referent: usize, queue: usize, pending: usize, zombie: usize }
fn off() -> &'static RefOff {
    static O: std::sync::OnceLock<RefOff> = std::sync::OnceLock::new();
    O.get_or_init(|| {
        let r = known().reference;
        let f = loaded(0, b"Ljava/lang/ref/FinalizerReference;");
        RefOff {
            referent: r.field("referent", "Ljava/lang/Object;").off(), queue: r.field("queue", "Ljava/lang/ref/ReferenceQueue;").off(), pending: r.field("pendingNext", "Ljava/lang/ref/Reference;").off(),
            zombie: f.map_or(0, |f| f.field("zombie", "Ljava/lang/Object;").off()),
        }
    })
}

#[derive(Default)]
struct Marker {
    stack: Vec<Ref>,
    soft: Vec<Ref>,
    weak: Vec<Ref>,
    fin: Vec<Ref>,
    phantom: Vec<Ref>,
}
impl Marker {
    #[inline]
    fn push(&mut self, r: Ref) { if r != 0 && heap::mark(r) { self.stack.push(r); } }
    fn maybe(&mut self, r: u32) { if r != 0 && heap::is_object(r) { self.push(r); } }
    /// Слова со стека: ссылка может лежать в любой половине слова, указатель в кучу — указывать внутрь объекта.
    fn range(&mut self, from: usize, to: usize, native: bool) {
        let mut p = from & !3;
        while p + 4 <= to { self.maybe(unsafe { *(p as *const u32) }); p += 4; }
        if native {
            let mut p = (from + 7) & !7;
            while p + 8 <= to { if let Some(r) = heap::holder(unsafe { *(p as *const usize) }) { self.push(r); } p += 8; }
        }
    }
    fn drain(&mut self) { while let Some(o) = self.stack.pop() { self.scan(o); } }
    /// То же несколькими потоками: на большой куче один стоял бы десятки миллисекунд, а это потерянные кадры. Работу делим через общую
    /// стопку: у кого накопилось, а кто-то простаивает, — отдаёт половину. Пометка атомарна, каждый объект достаётся одному.
    fn drain_wide(&mut self) {
        let n = (std::thread::available_parallelism().map_or(2, |n| n.get()) / 2).clamp(1, 6); if n == 1 { return self.drain() }
        struct Pool { work: Vec<Vec<Ref>>, idle: usize }
        let pool = Mutex::new(Pool { work: std::mem::take(&mut self.stack).chunks(256).map(<[_]>::to_vec).collect(), idle: 0 }); let hungry = AtomicU32::new(0);
        let work = || {
            let mut m = Marker::default();
            loop {
                while let Some(o) = m.stack.pop() {
                    m.scan(o);
                    if m.stack.len() > 256 && hungry.load(Relaxed) > 0 { let half = m.stack.len() / 2; let v = m.stack.drain(..half).collect(); pool.lock().unwrap().work.push(v); }
                }
                let mut g = pool.lock().unwrap(); let mut waiting = false;
                loop {
                    if let Some(v) = g.work.pop() { if waiting { g.idle -= 1; hungry.fetch_sub(1, Relaxed); } m.stack = v; break }
                    if !waiting { waiting = true; g.idle += 1; hungry.fetch_add(1, Relaxed); }
                    if g.idle == n { return m }
                    drop(g); std::thread::yield_now(); g = pool.lock().unwrap();
                }
            }
        };
        std::thread::scope(|s| {
            let others: Vec<_> = (1..n).map(|_| s.spawn(work)).collect(); let mut all = vec![work()]; all.extend(others.into_iter().map(|h| h.join().expect("разметка кучи")));
            for m in all { self.soft.extend(m.soft); self.weak.extend(m.weak); self.fin.extend(m.fin); self.phantom.extend(m.phantom); }
        });
    }
    #[inline]
    fn scan(&mut self, o: Ref) {
        {
            let c = class_of(o);
            if let Some(e) = c.elem {
                if e.prim == 0 { for &r in array::<Ref>(o) { self.push(r); } }
                return;
            }
            match c.kind {
                K_PLAIN => {}
                K_CLASS => {
                    let k: *const Class = heap::get(o, known().c_native);
                    if !k.is_null() { for &f in unsafe { &*k }.static_refs.lock().unwrap().iter() { self.push(heap::get(o, f as usize)); } }
                }
                k => {
                    let x = off();
                    for &f in &c.refs { if f as usize != x.referent { self.push(heap::get(o, f as usize)); } }
                    let r: Ref = heap::get(o, x.referent);
                    if r != 0 && !heap::marked(r) {
                        match k { K_SOFT => self.soft.push(o), K_WEAK => self.weak.push(o), K_FINALIZER => self.fin.push(o), K_PHANTOM => self.phantom.push(o), _ => self.push(r) }
                    }
                    return;
                }
            }
            for &f in &c.refs { self.push(heap::get(o, f as usize)); }
        }
    }
    /// Обнулить ссылки на умершие объекты; те, у кого есть очередь, — в список.
    fn clear(list: &mut Vec<Ref>, out: &mut Vec<Ref>) {
        let x = off();
        for o in list.drain(..) {
            let r: Ref = heap::get(o, x.referent);
            if r == 0 || heap::marked(r) { continue; }
            heap::put::<Ref>(o, x.referent, 0);
            if heap::get::<Ref>(o, x.queue) != 0 && heap::get::<Ref>(o, x.pending) == 0 { out.push(o); }
        }
    }
}

pub fn collect(t: &mut Thread) { collect_as(t, false) }

pub fn collect_as(t: &mut Thread, hard: bool) {
    let before = COUNT.load(Relaxed);
    let start = std::time::Instant::now();
    // по просьбе приложения мягкие ссылки не трогаем, как и Android: на них держатся кэши картинок
    PRESSURE.store((heap::LIVE.load(Relaxed) > heap::MAX / 2) as u32, Relaxed);
    let mut pending: Vec<Ref> = vec![];
    t.stop_world(|roots| {
        if COUNT.load(Relaxed) != before && !hard { return; } // пока ждали, собрал другой поток
        let mut m = Marker::default();
        each_class(|c| { let r = c.mirror(); if r != 0 { m.push(r); } });
        if let Some(s) = INTERNED.lock().unwrap().as_ref() { for &r in s.values() { m.push(r); } }
        for &r in &GLOBALS.lock().unwrap().0 { m.push(r); }
        crate::arm::jni::each_local(|r| m.push(r));
        for r in roots {
            m.range(r.native.0, r.native.1, true);
            m.range(r.regs.0, r.regs.1, false);
            for &x in &r.refs { m.push(x); }
        }
        let roots_ms = start.elapsed(); m.drain_wide(); let marked_ms = start.elapsed();
        if PRESSURE.load(Relaxed) == 0 {
            while !m.soft.is_empty() { for o in std::mem::take(&mut m.soft) { let r = heap::get(o, off().referent); m.push(r); } m.drain(); }
        }
        let (mut soft, mut weak) = (std::mem::take(&mut m.soft), std::mem::take(&mut m.weak));
        Marker::clear(&mut soft, &mut pending);
        Marker::clear(&mut weak, &mut pending);
        // объекты с finalize() живут до его выполнения
        while !m.fin.is_empty() {
            // сначала отобрать всех недостижимых и только потом метить: друг друга они не спасают
            let dead: Vec<Ref> = std::mem::take(&mut m.fin).into_iter().filter(|&o| { let r: Ref = heap::get(o, off().referent); r != 0 && !heap::marked(r) }).collect();
            for o in dead {
                let x = off();
                let r: Ref = heap::get(o, x.referent);
                heap::put(o, x.zombie, r);
                heap::put::<Ref>(o, x.referent, 0);
                m.push(r);
                pending.push(o);
            }
            m.drain();
        }
        let (mut soft, mut weak, mut ph) = (std::mem::take(&mut m.soft), std::mem::take(&mut m.weak), std::mem::take(&mut m.phantom));
        Marker::clear(&mut soft, &mut pending);
        Marker::clear(&mut weak, &mut pending);
        Marker::clear(&mut ph, &mut pending);
        for r in WEAK.lock().unwrap().iter_mut() { if *r != 0 && !heap::marked(*r) { *r = 0; } }
        drop_dead_monitors();
        let before = start.elapsed(); heap::sweep(); let (total, on) = (start.elapsed(), std::env::var_os("WR_GC").is_some());
        if on || crate::fps::on() && total.as_millis() >= 6 {
            let v = format!("gc: корни {roots_ms:.1?}, разметка {:.1?}, ссылки {:.1?}, уборка {:.1?}, живо {} МБ", marked_ms - roots_ms, before - marked_ms, total - before, heap::LIVE.load(Relaxed) >> 20);
            if on { eprintln!("{v}") } else { crate::prof::pause(v) }
        }
        COUNT.fetch_add(1, Relaxed);
        // дальше список держится сам: каждая ссылка указывает на следующую по кругу
        for i in 0..pending.len() { heap::put(pending[i], off().pending, pending[(i + 1) % pending.len()]); }
    });
    NANOS.fetch_add(start.elapsed().as_nanos() as u64, Relaxed);
    if std::env::var_os("WR_GC").is_some() { eprintln!("gc {} мс, живо {} КБ, в очередь {}", start.elapsed().as_millis(), heap::LIVE.load(Relaxed) / 1024, pending.len()); }
    if let Some(&first) = pending.first() {
        let c = loaded(0, b"Ljava/lang/ref/ReferenceQueue;");
        if let Some(c) = c.filter(|c| c.ready()) {
            let e = t.take_exception();
            // дальше разбирает ReferenceQueueDaemon: он ждёт на ReferenceQueue.class
            let _ = t.call(c.method("add", "(Ljava/lang/ref/Reference;)V"), &[first]);
            t.exception = e;
        }
    }
}

/// У объекта есть finalize(): завести FinalizerReference.
pub fn add_finalizer(t: &mut Thread, o: Ref) -> R<()> {
    let c = find_class(t, 0, b"Ljava/lang/ref/FinalizerReference;")?;
    interp::init_class(t, c)?;
    t.call(c.method("add", "(Ljava/lang/Object;)V"), &[o])?;
    Ok(())
}
