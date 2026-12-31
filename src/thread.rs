//! Поток Java = поток системы. Исключения, выделение объектов, остановка для сборщика, блокировки.
use crate::{
    class::{self, class_of, known, Class, Method},
    heap::{self, Local, Ref},
    interp, os,
};
use std::{
    cell::Cell,
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering::*},
        Condvar, Mutex, MutexGuard,
    },
    time::{Duration, Instant},
};

/// Исключение Java лежит в `Thread::exception`; сам признак пустой.
#[derive(Debug, Clone, Copy)]
pub struct Exc;
pub type R<T> = Result<T, Exc>;

/// Слов в стеке регистров потока (4 МБ адресов, память — по факту).
const STACK_WORDS: usize = 1 << 20;
pub const MAX_DEPTH: u32 = 6000;
/// Стек системы: на вызов Java уходит кадр интерпретатора.
pub const NATIVE_STACK: usize = 64 << 20;

pub struct Frame {
    pub method: &'static Method,
    /// Место в коде; обновляется перед всем, что может бросить исключение.
    pub pc: Cell<u32>,
    pub prev: *const Frame,
    pub regs: *mut u32,
}

pub struct Thread {
    pub id: u32,
    pub exception: Ref,
    pub local: Local,
    /// Объект java.lang.Thread.
    pub object: Ref,
    pub stack: *mut u32,
    pub top: *mut u32,
    /// Выше этого места кадры не начинать.
    pub limit: *mut u32,
    pub frame: *const Frame,
    pub depth: u32,
    pub shared: &'static Shared,
    /// Класс, чей код вызвал нативный метод… для VMStack.
    pub env: *mut u8,
    /// (класс, метод интерфейса) → что выполнять
    pub icache: Box<[[usize; 3]; ICACHE]>,
}
pub const ICACHE: usize = 512;

/// Видно другим потокам.
pub struct Shared {
    pub id: u32,
    /// Поток не трогает кучу: сборщик может работать, не дожидаясь его.
    safe: AtomicBool,
    /// Границы стека системы, которые надо просмотреть.
    sp: AtomicUsize,
    hi: usize,
    regs: AtomicUsize,
    regs_top: AtomicUsize,
    pub object: AtomicU32,
    exception: AtomicU32,
    pub interrupted: AtomicBool,
    park: Mutex<ParkState>,
    pub wake: Condvar,
    pub waiting_on: AtomicU32,
    pub thread: AtomicUsize,
    /// 0 работает, 1 ждёт замок, 2 ждёт, 3 ждёт с временем, 4 завершён
    pub state: AtomicU32,
}
#[derive(Default)]
struct ParkState { permit: bool, notified: bool }

static THREADS: Mutex<Vec<&'static Shared>> = Mutex::new(Vec::new());
static STOP: AtomicBool = AtomicBool::new(false);
/// Потоку пора отвлечься: 1 — остановка мира, 2 — замер (`prof.rs`). Один флаг на обе причины, чтобы `poll` стоил одно чтение.
pub static WAKE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
static WORLD: Mutex<()> = Mutex::new(());
static WORLD_CV: Condvar = Condvar::new();
static GC_LOCK: Mutex<()> = Mutex::new(());
static NEXT_ID: AtomicU32 = AtomicU32::new(1);
static FREE_IDS: Mutex<Vec<u32>> = Mutex::new(Vec::new());

thread_local!(static CURRENT: Cell<*mut Thread> = const { Cell::new(std::ptr::null_mut()) });
pub fn current() -> &'static mut Thread { unsafe { &mut *CURRENT.get() } }
pub fn attached() -> bool { !CURRENT.get().is_null() }

/// Указатель стека; сохраняемые регистры перед этим сброшены в стек.
#[inline(never)]
fn with_spilled<T>(f: impl FnOnce(usize) -> T) -> T {
    let mut regs = [0usize; 16];
    unsafe {
        #[cfg(target_arch = "aarch64")]
        std::arch::asm!(
            "stp x19, x20, [{0}]", "stp x21, x22, [{0}, #16]", "stp x23, x24, [{0}, #32]", "stp x25, x26, [{0}, #48]", "stp x27, x28, [{0}, #64]",
            in(reg) regs.as_mut_ptr());
        #[cfg(target_arch = "x86_64")]
        std::arch::asm!(
            "mov [{0}], rbx", "mov [{0} + 8], rbp", "mov [{0} + 16], r12", "mov [{0} + 24], r13", "mov [{0} + 32], r14", "mov [{0} + 40], r15", "mov [{0} + 48], rsi", "mov [{0} + 56], rdi",
            in(reg) regs.as_mut_ptr());
    }
    let r = f(std::hint::black_box(regs.as_ptr()) as usize);
    std::hint::black_box(&regs);
    r
}

impl Thread {
    /// Сделать текущий поток системы потоком Java.
    pub fn attach() -> &'static mut Thread {
        let hi = os::stack_hi();
        let id = FREE_IDS.lock().unwrap().pop().unwrap_or_else(|| NEXT_ID.fetch_add(1, Relaxed));
        let stack = os::reserve(STACK_WORDS * 4) as *mut u32;
        assert!(os::commit(stack as _, STACK_WORDS * 4));
        let shared: &'static Shared = Box::leak(Box::new(Shared {
            id, safe: AtomicBool::new(true), sp: AtomicUsize::new(hi), hi, regs: AtomicUsize::new(stack as usize), regs_top: AtomicUsize::new(stack as usize), object: AtomicU32::new(0), exception: AtomicU32::new(0),
            interrupted: AtomicBool::new(false), park: Mutex::new(ParkState::default()), wake: Condvar::new(), waiting_on: AtomicU32::new(0), thread: AtomicUsize::new(0), state: AtomicU32::new(0),
        }));
        let t = Box::leak(Box::new(Thread { id, exception: 0, local: Local::new(), object: 0, stack, top: stack, limit: unsafe { stack.add(STACK_WORDS - 1024) }, frame: std::ptr::null(), depth: 0, shared, env: std::ptr::null_mut(), icache: Box::new([[0; 3]; ICACHE]) }));
        shared.thread.store(t as *mut _ as usize, Relaxed);
        CURRENT.set(t);
        THREADS.lock().unwrap().push(shared);
        t.leave_safe();
        t
    }
    pub fn detach(&mut self) {
        self.enter_safe();
        self.shared.state.store(4, Release);
        self.shared.object.store(0, Relaxed);
        THREADS.lock().unwrap().retain(|s| !std::ptr::eq(*s, self.shared));
        CURRENT.set(std::ptr::null_mut());
        os::unmap(self.stack as _, STACK_WORDS * 4);
        FREE_IDS.lock().unwrap().push(self.id);
    }

    // ---- остановка мира ----

    #[inline(always)]
    pub fn poll(&mut self) { if WAKE.load(Relaxed) != 0 { self.pause(); } }
    #[cold]
    fn pause(&mut self) { let w = WAKE.load(Relaxed); if w & 2 != 0 { crate::prof::sample(self); } if w & 1 != 0 { self.safe(|| ()); } }

    fn publish(&self, sp: usize) {
        let s = self.shared;
        s.sp.store(sp, Relaxed);
        s.regs_top.store(self.top as usize, Relaxed);
        s.object.store(self.object, Relaxed);
        s.exception.store(self.exception, Relaxed);
    }
    pub fn enter_safe(&mut self) {
        with_spilled(|sp| self.publish(sp));
        let _g = WORLD.lock().unwrap();
        self.shared.safe.store(true, SeqCst);
        WORLD_CV.notify_all();
    }
    pub fn leave_safe(&mut self) {
        let mut g = WORLD.lock().unwrap();
        while STOP.load(SeqCst) { g = WORLD_CV.wait(g).unwrap(); }
        self.shared.safe.store(false, SeqCst);
    }
    /// Долгое или блокирующее действие без обращения к куче: сборщик его не ждёт.
    #[inline(never)]
    pub fn safe<T>(&mut self, f: impl FnOnce() -> T) -> T {
        if self.shared.safe.load(Relaxed) { return f(); }
        with_spilled(|sp| {
            self.publish(sp);
            {
                let _g = WORLD.lock().unwrap();
                self.shared.safe.store(true, SeqCst);
                WORLD_CV.notify_all();
            }
            let r = f();
            self.leave_safe();
            r
        })
    }
    /// Внутри `safe`: на время `f` снова обращаться к куче (нативный код зовёт Java).
    pub fn back<T>(&mut self, f: impl FnOnce(&mut Thread) -> T) -> T {
        self.leave_safe();
        let r = f(self);
        self.enter_safe();
        r
    }
    pub fn lock<'a, T>(&mut self, m: &'a Mutex<T>) -> MutexGuard<'a, T> {
        // выходить из `safe` с захваченным замком нельзя: там ждут конца сборки, а сборщику может понадобиться этот же замок
        loop { if let Ok(g) = m.try_lock() { return g } self.safe(|| drop(m.lock().unwrap())) }
    }

    /// Остановить остальные потоки и выполнить `f` с их стеками: (системный от, до), (регистры от, до), отдельные ссылки.
    pub fn stop_world(&mut self, f: impl FnOnce(&[Roots])) {
        let lock = self.lock(&GC_LOCK);
        with_spilled(|sp| {
            self.publish(sp);
            let mut g = WORLD.lock().unwrap();
            STOP.store(true, SeqCst); WAKE.fetch_or(1, SeqCst);
            let all = THREADS.lock().unwrap().clone();
            let begin = std::time::Instant::now(); let mut late = None;
            for s in &all { while s.id != self.id && !s.safe.load(SeqCst) { late = Some(*s); g = WORLD_CV.wait(g).unwrap(); } }
            if let (Some(s), true) = (late, begin.elapsed().as_millis() >= 4 && (crate::fps::on() || std::env::var_os("WR_GC").is_some())) {
                // поток уже стоит — его кадры можно читать
                let mut v = vec![]; let mut f = unsafe { (*(s.thread.load(Relaxed) as *const Thread)).frame }; while !f.is_null() && v.len() < 5 { let x = unsafe { &*f }; v.push(x.method.full()); f = x.prev; }
                eprintln!("сборка ждала {} мс: {}", begin.elapsed().as_millis(), v.join(" < "));
            }
            let roots: Vec<Roots> = all.iter().map(|s| Roots {
                native: (s.sp.load(Relaxed), s.hi), regs: (s.regs.load(Relaxed), s.regs_top.load(Relaxed)), refs: [s.object.load(Relaxed), s.exception.load(Relaxed)],
            }).collect();
            for s in &all { unsafe { (*(s.thread.load(Relaxed) as *mut Thread)).local = Local::new() } }
            f(&roots);
            STOP.store(false, SeqCst); WAKE.fetch_and(!1, SeqCst);
            WORLD_CV.notify_all();
        });
        drop(lock);
    }

    // ---- выделение ----

    /// Обнулённая память без класса.
    pub fn alloc_raw(&mut self, size: usize) -> R<Ref> {
        if heap::SINCE_GC.load(Relaxed) > heap::LIMIT.load(Relaxed) { crate::gc::collect(self); }
        let r = heap::alloc(&mut self.local, size);
        if r != 0 { return Ok(r); }
        crate::gc::collect(self);
        match heap::alloc(&mut self.local, size) {
            0 => Err(self.throw("Ljava/lang/OutOfMemoryError;", &format!("Failed to allocate a {size} byte allocation"))),
            r => Ok(r),
        }
    }
    #[inline]
    pub fn new_object(&mut self, c: &'static Class) -> R<Ref> {
        let r = self.alloc_raw(c.size as usize)?;
        heap::put(r, 0, c.mirror());
        if c.finalizable { crate::gc::add_finalizer(self, r)?; }
        Ok(r)
    }
    /// `c` — класс массива.
    pub fn new_array(&mut self, c: &'static Class, n: i32) -> R<Ref> {
        if n < 0 { return Err(self.throw("Ljava/lang/NegativeArraySizeException;", &n.to_string())); }
        let bytes = ((n as usize) << c.shift) + ARRAY_DATA;
        if bytes >= heap::MAX { return Err(self.throw("Ljava/lang/OutOfMemoryError;", &format!("Failed to allocate a {bytes} byte allocation"))); }
        let r = self.alloc_raw(bytes)?;
        heap::put(r, 0, c.mirror());
        heap::put(r, 8, n);
        Ok(r)
    }
    pub fn array_of(&mut self, elem: &str, n: usize) -> R<Ref> {
        let c = class::find_class(self, 0, format!("[{elem}").as_bytes())?;
        self.new_array(c, n as i32)
    }
    pub fn new_bytes(&mut self, b: &[u8]) -> R<Ref> {
        let a = self.array_of("B", b.len())?;
        array_mut::<u8>(a).copy_from_slice(b);
        Ok(a)
    }
    pub fn string_array(&mut self, v: &[String]) -> R<Ref> {
        let a = self.array_of("Ljava/lang/String;", v.len())?;
        for (i, s) in v.iter().enumerate() { let s = self.string(s)?; array_mut::<Ref>(a)[i] = s; }
        Ok(a)
    }

    // ---- строки ----

    pub fn string16(&mut self, s: &[u16]) -> R<Ref> {
        let small = s.iter().all(|&c| c.wrapping_sub(1) < 0x7f);
        let r = self.alloc_raw(STR_DATA + if small { s.len() } else { s.len() * 2 })?;
        heap::put(r, 0, known().string.mirror());
        heap::put(r, 8, (s.len() as u32) << 1 | !small as u32);
        unsafe {
            if small { let p = heap::at::<u8>(r, STR_DATA); for (i, &c) in s.iter().enumerate() { *p.add(i) = c as u8; } }
            else { std::ptr::copy_nonoverlapping(s.as_ptr(), heap::at(r, STR_DATA), s.len()); }
        }
        Ok(r)
    }
    pub fn string(&mut self, s: &str) -> R<Ref> {
        if s.bytes().all(|c| c.wrapping_sub(1) < 0x7f) { return self.ascii(s.as_bytes()); }
        self.string16(&s.encode_utf16().collect::<Vec<_>>())
    }
    /// Байты 1..=127.
    pub fn ascii(&mut self, s: &[u8]) -> R<Ref> {
        let r = self.alloc_raw(STR_DATA + s.len())?;
        heap::put(r, 0, known().string.mirror());
        heap::put(r, 8, (s.len() as u32) << 1);
        unsafe { std::ptr::copy_nonoverlapping(s.as_ptr(), heap::at(r, STR_DATA), s.len()) };
        Ok(r)
    }
    pub fn intern(&mut self, r: Ref) -> Ref {
        let k = chars(r);
        *self.lock(&INTERNED).get_or_insert_with(HashMap::new).entry(k).or_insert(r)
    }

    // ---- исключения ----

    pub fn throw(&mut self, desc: &str, msg: &str) -> Exc {
        if std::env::var_os("WR_THROW").is_some() { eprintln!("throw {desc} {msg}\n{}", self.trace()); }
        self.exception = 0;
        if let Err(e) = self.make_throwable(desc, msg) { return e; }
        Exc
    }
    fn make_throwable(&mut self, desc: &str, msg: &str) -> R<()> {
        let c = class::find_class(self, 0, desc.as_bytes())?;
        interp::init_class(self, c)?;
        let o = self.new_object(c)?;
        let one = c.own_method(class::sym(b"<init>"), class::sym(b"(Ljava/lang/String;)V")).map(|m| unsafe { &*(m as *const Method) });
        match one {
            Some(m) => { let s = self.string(msg)?; self.call(m, &[o, s])?; }
            None => { self.call(c.method("<init>", "()V"), &[o])?; heap::put(o, known().throwable.field("detailMessage", "Ljava/lang/String;").off(), self.string(msg)?); }
        }
        self.exception = o;
        Ok(())
    }
    pub fn throw_ref(&mut self, o: Ref) -> Exc { self.exception = o; Exc }
    pub fn npe(&mut self, msg: &str) -> Exc { self.throw("Ljava/lang/NullPointerException;", msg) }
    pub fn take_exception(&mut self) -> Ref { std::mem::take(&mut self.exception) }

    /// Стек вызовов для отладки движка.
    pub fn trace(&self) -> String {
        let (mut s, mut f, mut n) = (String::new(), self.frame, 0);
        while !f.is_null() && n < 40 {
            let x = unsafe { &*f };
            s += &format!("    at {} @{:#x}\n", x.method.full(), x.pc.get());
            f = x.prev;
            n += 1;
        }
        s
    }

    // ---- вызовы ----

    pub fn call(&mut self, m: &'static Method, args: &[u32]) -> R<u64> {
        debug_assert_eq!(args.len(), m.ins as usize, "{}", m.full());
        interp::invoke(self, m, args.as_ptr())
    }
    /// С поиском переопределения у `args[0]`.
    pub fn call_virtual(&mut self, m: &'static Method, args: &[u32]) -> R<u64> {
        if args[0] == 0 { return Err(self.npe(&format!("{} on null", m.full()))); }
        let m = interp::select(self, class_of(args[0]), m)?;
        self.call(m, args)
    }
    pub fn enter(&mut self) -> R<()> {
        self.poll();
        self.depth += 1;
        if self.depth > MAX_DEPTH || self.top as usize + 4096 > self.stack as usize + STACK_WORDS * 4 {
            // место, чтобы создать само исключение
            self.depth -= 500;
            let e = self.throw("Ljava/lang/StackOverflowError;", "stack size 8192KB");
            self.depth += 499;
            return Err(e);
        }
        Ok(())
    }
}

pub struct Roots {
    pub native: (usize, usize),
    pub regs: (usize, usize),
    pub refs: [Ref; 2],
}

// ---- массивы и строки в куче ----

/// Данные массива: и для 8-байтных элементов выровнены.
pub const ARRAY_DATA: usize = 16;
pub const STR_DATA: usize = 16;

#[inline(always)]
pub fn array_len(a: Ref) -> usize { heap::get::<u32>(a, 8) as usize }
#[inline(always)]
pub fn array<T>(a: Ref) -> &'static [T] { unsafe { std::slice::from_raw_parts(heap::at(a, ARRAY_DATA), array_len(a)) } }
#[inline(always)]
pub fn array_mut<T>(a: Ref) -> &'static mut [T] { unsafe { std::slice::from_raw_parts_mut(heap::at(a, ARRAY_DATA), array_len(a)) } }

#[inline(always)]
pub fn str_len(s: Ref) -> usize { (heap::get::<u32>(s, 8) >> 1) as usize }
pub fn str_narrow(s: Ref) -> Option<&'static [u8]> {
    if heap::get::<u32>(s, 8) & 1 == 0 { Some(unsafe { std::slice::from_raw_parts(heap::at(s, STR_DATA), str_len(s)) }) } else { None }
}
pub fn str_wide(s: Ref) -> &'static [u16] { unsafe { std::slice::from_raw_parts(heap::at(s, STR_DATA), str_len(s)) } }
#[inline(always)]
pub fn char_at(s: Ref, i: usize) -> u16 {
    if heap::get::<u32>(s, 8) & 1 == 0 { heap::get::<u8>(s, STR_DATA + i) as u16 } else { heap::get(s, STR_DATA + i * 2) }
}
pub fn chars(s: Ref) -> Vec<u16> { match str_narrow(s) { Some(b) => b.iter().map(|&x| x as u16).collect(), None => str_wide(s).to_vec() } }
pub fn text(s: Ref) -> String {
    if s == 0 { return "null".into(); }
    match str_narrow(s) { Some(b) => String::from_utf8_lossy(b).into_owned(), None => String::from_utf16_lossy(str_wide(s)) }
}
pub static INTERNED: Mutex<Option<HashMap<Vec<u16>, Ref>>> = Mutex::new(None);

pub fn threads() -> Vec<&'static Shared> { THREADS.lock().unwrap().clone() }

// ---- блокировки ----
// Слово блокировки — как в ART (его читает Java-код Object): 00 — лёгкий замок [счётчик 28..16][поток 15..0],
// 01 — номер полного замка, 10 — identityHashCode.

const LW: usize = 4;
const KIND: u32 = 3 << 30;
const FAT: u32 = 1 << 30;
const HASH: u32 = 2 << 30;

pub struct Monitor {
    s: Mutex<Mon>,
    enter: Condvar,
    obj: AtomicU32,
}
struct Mon { owner: u32, count: u32, hash: u32, waiters: Vec<&'static Shared> }
static MONITORS: Mutex<(Vec<&'static Monitor>, Vec<u32>)> = Mutex::new((Vec::new(), Vec::new()));

fn lw(o: Ref) -> &'static AtomicU32 { unsafe { &*heap::at::<AtomicU32>(o, LW) } }
fn fat(w: u32) -> &'static Monitor { MONITORS.lock().unwrap().0[(w & !KIND) as usize] }

/// Превратить слово `w` в полный замок с тем же владельцем. Возвращает `None`, если слово успели поменять.
fn inflate(o: Ref, w: u32) -> Option<&'static Monitor> {
    let mut g = MONITORS.lock().unwrap();
    let st = match w & KIND { HASH => Mon { owner: 0, count: 0, hash: w & !KIND, waiters: vec![] }, _ => Mon { owner: w & 0xffff, count: (w >> 16) + 1, hash: 0, waiters: vec![] } };
    let i = match g.1.pop() { Some(i) => i, None => { g.0.push(Box::leak(Box::new(Monitor { s: Mutex::new(Mon { owner: 0, count: 0, hash: 0, waiters: vec![] }), enter: Condvar::new(), obj: AtomicU32::new(0) }))); g.0.len() as u32 - 1 } };
    let m = g.0[i as usize];
    *m.s.lock().unwrap() = st;
    m.obj.store(o, Relaxed);
    if lw(o).compare_exchange(w, FAT | i, AcqRel, Relaxed).is_err() { m.obj.store(0, Relaxed); g.1.push(i); return None; }
    Some(m)
}

/// Освободить полные замки мёртвых объектов (зовёт сборщик до очистки).
pub fn drop_dead_monitors() {
    let mut g = MONITORS.lock().unwrap();
    for i in 0..g.0.len() {
        let o = g.0[i].obj.load(Relaxed);
        if o != 0 && !heap::marked(o) { g.0[i].obj.store(0, Relaxed); g.1.push(i as u32); }
    }
}

pub fn monitor_enter(t: &mut Thread, o: Ref) {
    let me = t.id;
    let mut spins = 0;
    loop {
        let w = lw(o).load(Relaxed);
        if w == 0 { if lw(o).compare_exchange_weak(0, me, Acquire, Relaxed).is_ok() { return; } continue; }
        match w & KIND {
            0 if w & 0xffff == me => {
                if w >> 16 & 0xfff == 0xfff { inflate(o, w); continue; }
                if lw(o).compare_exchange(w, w + (1 << 16), Relaxed, Relaxed).is_ok() { return; }
            }
            0 => {
                spins += 1;
                if spins < 60 { std::hint::spin_loop(); continue; }
                if spins < 70 { t.poll(); std::thread::yield_now(); continue; }
                inflate(o, w);
            }
            HASH => { inflate(o, w); }
            _ => {
                let m = fat(w);
                {
                    let mut s = m.s.lock().unwrap();
                    if s.owner == 0 { s.owner = me; s.count = 1; return; }
                    if s.owner == me { s.count += 1; return; }
                }
                t.shared.state.store(1, Relaxed);
                t.safe(|| {
                    let mut s = m.s.lock().unwrap();
                    while s.owner != 0 { s = m.enter.wait(s).unwrap(); }
                    s.owner = me;
                    s.count = 1;
                });
                t.shared.state.store(0, Relaxed);
                return;
            }
        }
    }
}

pub fn monitor_exit(t: &mut Thread, o: Ref) -> R<()> {
    let me = t.id;
    loop {
        let w = lw(o).load(Relaxed);
        match w & KIND {
            0 if w & 0xffff == me => {
                let n = if w >> 16 == 0 { 0 } else { w - (1 << 16) };
                if lw(o).compare_exchange(w, n, Release, Relaxed).is_ok() { return Ok(()); }
            }
            FAT => {
                let m = fat(w);
                let mut s = m.s.lock().unwrap();
                if s.owner != me { break; }
                s.count -= 1;
                if s.count == 0 { s.owner = 0; m.enter.notify_one(); }
                return Ok(());
            }
            _ => break,
        }
    }
    Err(t.throw("Ljava/lang/IllegalMonitorStateException;", "object not locked by thread before unlock"))
}

pub fn holds_lock(t: &Thread, o: Ref) -> bool {
    let w = lw(o).load(Relaxed);
    match w & KIND { 0 => w & 0xffff == t.id, FAT => fat(w).s.lock().unwrap().owner == t.id, _ => false }
}

fn owned(t: &mut Thread, o: Ref) -> R<&'static Monitor> {
    if !holds_lock(t, o) { return Err(t.throw("Ljava/lang/IllegalMonitorStateException;", "object not locked by thread before notify()")); }
    loop {
        let w = lw(o).load(Relaxed);
        if w & KIND == FAT { return Ok(fat(w)); }
        if let Some(m) = inflate(o, w) { return Ok(m); }
    }
}

/// `None` — без ограничения времени.
pub fn wait(t: &mut Thread, o: Ref, time: Option<Duration>) -> R<()> {
    let m = owned(t, o)?;
    let sh = t.shared;
    if sh.interrupted.swap(false, AcqRel) { return Err(t.throw("Ljava/lang/InterruptedException;", "")); }
    let me = t.id;
    sh.park.lock().unwrap().notified = false;
    let count = {
        let mut s = m.s.lock().unwrap();
        s.waiters.push(sh);
        let c = s.count;
        s.owner = 0;
        s.count = 0;
        m.enter.notify_one();
        c
    };
    sh.waiting_on.store(o, Relaxed);
    sh.state.store(if time.is_some() { 3 } else { 2 }, Relaxed);
    t.safe(|| {
        let until = time.and_then(|d| Instant::now().checked_add(d));
        let mut p = sh.park.lock().unwrap();
        while !p.notified && !sh.interrupted.load(Acquire) {
            match until {
                None => p = sh.wake.wait(p).unwrap(),
                Some(u) => {
                    let left = u.saturating_duration_since(Instant::now());
                    if left.is_zero() { break; }
                    p = sh.wake.wait_timeout(p, left).unwrap().0;
                }
            }
        }
        drop(p);
        let mut s = m.s.lock().unwrap();
        s.waiters.retain(|x| !std::ptr::eq(*x, sh));
        while s.owner != 0 { s = m.enter.wait(s).unwrap(); }
        s.owner = me;
        s.count = count;
    });
    sh.state.store(0, Relaxed);
    sh.waiting_on.store(0, Relaxed);
    if !sh.park.lock().unwrap().notified && sh.interrupted.swap(false, AcqRel) { return Err(t.throw("Ljava/lang/InterruptedException;", "")); }
    Ok(())
}

pub fn notify(t: &mut Thread, o: Ref, all: bool) -> R<()> {
    if holds_lock(t, o) && lw(o).load(Relaxed) & KIND == 0 { return Ok(()); } // лёгкий замок: никто не ждёт
    let m = owned(t, o)?;
    let mut s = m.s.lock().unwrap();
    let n = if all { s.waiters.len() } else { 1.min(s.waiters.len()) };
    for w in s.waiters.drain(..n) {
        w.park.lock().unwrap().notified = true;
        w.wake.notify_all();
    }
    Ok(())
}

static SEED: AtomicU64 = AtomicU64::new(0x9e37_79b9_7f4a_7c15);
pub fn identity_hash(o: Ref) -> u32 {
    if o == 0 { return 0; }
    loop {
        let w = lw(o).load(Relaxed);
        let fresh = || {
            let mut x = SEED.fetch_add(0x9e37_79b9_7f4a_7c15, Relaxed);
            x = (x ^ x >> 30).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            ((x ^ x >> 27) as u32 & 0x0fff_ffff).max(1)
        };
        match w & KIND {
            HASH => return w & 0x0fff_ffff,
            FAT => {
                let m = fat(w);
                let mut s = m.s.lock().unwrap();
                if s.hash == 0 { s.hash = fresh(); }
                return s.hash;
            }
            _ if w == 0 => { let h = fresh(); if lw(o).compare_exchange(0, HASH | h, Relaxed, Relaxed).is_ok() { return h; } }
            _ => { inflate(o, w); }
        }
    }
}

/// LockSupport.park: `None` — без ограничения времени.
pub fn park(t: &mut Thread, time: Option<Duration>) {
    let sh = t.shared;
    {
        let mut p = sh.park.lock().unwrap();
        if std::mem::take(&mut p.permit) || sh.interrupted.load(Acquire) { return; }
    }
    sh.state.store(if time.is_some() { 3 } else { 2 }, Relaxed);
    t.safe(|| {
        let until = time.and_then(|d| Instant::now().checked_add(d));
        let mut p = sh.park.lock().unwrap();
        while !p.permit && !sh.interrupted.load(Acquire) {
            match until {
                None => p = sh.wake.wait(p).unwrap(),
                Some(u) => {
                    let left = u.saturating_duration_since(Instant::now());
                    if left.is_zero() { break; }
                    p = sh.wake.wait_timeout(p, left).unwrap().0;
                }
            }
        }
        p.permit = false;
    });
    sh.state.store(0, Relaxed);
}
pub fn unpark(s: &Shared) {
    s.park.lock().unwrap().permit = true;
    s.wake.notify_all();
}
pub fn interrupt(s: &Shared) {
    let _g = s.park.lock().unwrap();
    s.interrupted.store(true, Release);
    s.wake.notify_all();
}
pub fn sleep(t: &mut Thread, d: Duration) -> R<()> {
    let sh = t.shared;
    sh.state.store(3, Relaxed);
    t.safe(|| {
        let until = Instant::now() + d;
        let mut p = sh.park.lock().unwrap();
        while !sh.interrupted.load(Acquire) {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() { break; }
            p = sh.wake.wait_timeout(p, left).unwrap().0;
        }
    });
    sh.state.store(0, Relaxed);
    if sh.interrupted.swap(false, AcqRel) { return Err(t.throw("Ljava/lang/InterruptedException;", "")); }
    Ok(())
}
