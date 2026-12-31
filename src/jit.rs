//! Транслятор DEX → x86-64 для часто вызываемых методов.
//!
//! Простой и предсказуемый: команда за командой, регистры DEX остаются в памяти там же, где у интерпретатора, кадр (`Frame`)
//! такой же. Поэтому сборщику мусора, исключениям и стекам вызовов всё равно, кто выполняет метод, а перейти из
//! интерпретатора в готовый код можно на любом витке цикла. Редкие команды и все ошибки выполняет сам интерпретатор
//! (`interp::step`), так что ответ всегда один и тот же. Код собирает отдельный поток: приложение его не ждёт.
//!
//! rbx — регистры DEX, r12 — кадр, r13 — флаг «потоку пора отвлечься», r14 — `Thread`, r15 — начало кучи.
//! `WR_JAVA_JIT=0` — выключить, `=sync` — собирать сразу и с первого вызова (для сверки).
use crate::{class::*, dex::NO_INDEX, heap, insn, interp, thread::*};
use std::sync::{atomic::{AtomicBool, AtomicU64, Ordering::*}, Condvar, Mutex, OnceLock};

/// Результат кода: значение и «брошено исключение».
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Ret { pub val: u64, pub err: u64 }

/// Готовый код метода: где начало тела и куда можно войти.
pub struct Code { pub body: u64, pub fast: u64, at: Vec<(u32, u64)> }
impl Code { fn entry(&self, pc: u32) -> Option<u64> { self.at.binary_search_by_key(&pc, |x| x.0).ok().map(|i| self.at[i].1) } }

#[derive(Clone, Copy, PartialEq)]
enum Mode { Off, On, Sync }
fn mode() -> Mode {
    static M: OnceLock<Mode> = OnceLock::new();
    *M.get_or_init(|| match std::env::var("WR_JAVA_JIT").as_deref() {
        Ok("0") => Mode::Off, _ if !cfg!(target_arch = "x86_64") || std::env::var_os("WR_WATCH").is_some() => Mode::Off,
        Ok("sync") => Mode::Sync, _ => Mode::On,
    })
}
/// После скольких вызовов и витков собирать.
const HOT: u32 = 80;
const TOO_BIG: u32 = 16000;

static QUEUE: (Mutex<Vec<&'static Method>>, Condvar) = (Mutex::new(vec![]), Condvar::new());

/// Метод вызвали или прошёл виток цикла; `true` — готовый код уже есть.
#[inline(always)]
pub fn warm(m: &'static Method) -> bool {
    if !m.jit.load(Acquire).is_null() { return true }
    let n = m.hot.load(Relaxed); if n == u32::MAX { return false } m.hot.store(n + 1, Relaxed);
    if n + 1 >= HOT || SYNC.load(Relaxed) { return heat(m) } false
}
static SYNC: AtomicBool = AtomicBool::new(false);
#[cold]
fn heat(m: &'static Method) -> bool {
    m.hot.store(u32::MAX, Relaxed);
    match mode() {
        Mode::Off => false,
        Mode::Sync => { SYNC.store(true, Relaxed); build(m); !m.jit.load(Acquire).is_null() }
        Mode::On => { queue(m); false }
    }
}
fn queue(m: &'static Method) {
    static T: std::sync::Once = std::sync::Once::new();
    T.call_once(|| { std::thread::Builder::new().name("jit".into()).stack_size(4 << 20).spawn(|| loop { let m = { let mut g = QUEUE.0.lock().unwrap(); loop { if let Some(m) = g.pop() { break m } g = QUEUE.1.wait(g).unwrap(); } }; build(m); }).unwrap(); });
    QUEUE.0.lock().unwrap().push(m); QUEUE.1.notify_one();
}
/// Включить режим сверки до первого метода.
pub fn init() { if mode() == Mode::Sync { SYNC.store(true, Relaxed); } }

static STATS: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
pub fn stats() { eprintln!("код Java: методов {}, не взялись {}, {} КБ, сборка {} мс", STATS[0].load(Relaxed), STATS[1].load(Relaxed), STATS[2].load(Relaxed) >> 10, STATS[3].load(Relaxed) / 1_000_000); }

fn build(m: &'static Method) {
    let t0 = std::time::Instant::now();
    #[cfg(target_arch = "x86_64")]
    match x86::compile(m) {
        Some(c) => {
            let fast = c.fast; let old = m.jit.swap(Box::leak(Box::new(c)), AcqRel); if m.access & ACC_SYNCHRONIZED == 0 { m.fast.store(fast, Release); }
            if old.is_null() { STATS[0].fetch_add(1, Relaxed); }
        }
        None => { STATS[1].fetch_add(1, Relaxed); }
    }
    STATS[3].fetch_add(t0.elapsed().as_nanos() as u64, Relaxed); let _ = m;
}

/// Адрес, по которому готовый код зовёт ещё не собранный метод.
pub fn stub() -> u64 {
    #[cfg(target_arch = "x86_64")]
    if mode() != Mode::Off { return x86::stub() }
    0
}

/// Выполнить собранный метод с места `pc`. `None` — такого входа нет.
#[inline(always)]
pub fn enter(t: &mut Thread, m: &'static Method, regs: *mut u32, frame: &Frame, pc: u32) -> Option<R<u64>> {
    #[cfg(target_arch = "x86_64")]
    unsafe {
        let c = m.jit.load(Acquire); if c.is_null() { return None } let c = &*c;
        let to = if pc == 0 { c.body } else { c.entry(pc)? };
        let r = x86::enter(t, regs, frame, to); return Some(if r.err != 0 { Err(Exc) } else { Ok(r.val) })
    }
    #[cfg(not(target_arch = "x86_64"))]
    { let _ = (t, m, regs, frame, pc); None }
}

#[cfg(target_arch = "x86_64")]
mod x86 {
    use super::*;
    use crate::arm::asm::*;
    use std::mem::{offset_of, size_of};
    use Rm::{M, R as D, X};

    const REGS: u8 = RBX; const FRAME: u8 = 12; const WAKE_: u8 = 13; const T: u8 = 14; const HEAP: u8 = 15;
    const SIZE: usize = 96 << 20; const CHUNK: usize = 1 << 20;
    /// Место под пять аргументов вызова — над адресом возврата тела.
    const BUF: i32 = 16;
    const fn th(o: usize) -> Rm { M(T, o as i32) }
    const TOP: usize = offset_of!(Thread, top); const TFRAME: usize = offset_of!(Thread, frame); const DEPTH: usize = offset_of!(Thread, depth); const LIMIT: usize = offset_of!(Thread, limit); const EXC: usize = offset_of!(Thread, exception);
    const F_M: i32 = offset_of!(Frame, method) as i32; const F_PC: i32 = offset_of!(Frame, pc) as i32; const F_PREV: i32 = offset_of!(Frame, prev) as i32; const F_REGS: i32 = offset_of!(Frame, regs) as i32;

    struct Cache { base: u64, rw: u64, at: u64, full: u64, stub: u64, exc: u64 }
    static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
    static ENTRY: AtomicU64 = AtomicU64::new(0); static STUB: AtomicU64 = AtomicU64::new(0);

    unsafe extern "sysv64" fn h_invoke(t: *mut Thread, m: *const Method, args: *const u32) -> Ret { ret(interp::invoke(&mut *t, &*m, args)) }
    /// Одна команда интерпретатором.
    unsafe extern "sysv64" fn h_step(t: *mut Thread, f: *const Frame, pc: u32) -> Ret { let f = &*f; ret(interp::step(&mut *t, f.method, f.regs, f, pc as usize)) }
    /// …которую не вышло собрать целиком: класс или метод ещё не были найдены. Понадобилась много раз — собрать метод заново.
    unsafe extern "sysv64" fn h_late(t: *mut Thread, f: *const Frame, pc: u32) -> Ret {
        let m = (*f).method; let n = m.late.fetch_add(1, Relaxed); if n == 150 || n == 3000 { if mode() == Mode::Sync { build(m) } else { queue(m) } }
        h_step(t, f, pc)
    }
    unsafe extern "sysv64" fn h_poll(t: *mut Thread) { (*t).poll() }
    unsafe extern "sysv64" fn h_new(t: *mut Thread, c: *const Class) -> Ret { ret((*t).new_object(&*c).map(|x| x as u64)) }
    unsafe extern "sysv64" fn h_is(o: heap::Ref, c: *const Class) -> u32 { class_of(o).assignable(&*c) as u32 }
    /// Куда идти с исключением: адрес обработчика или 0.
    unsafe extern "sysv64" fn h_catch(t: *mut Thread, f: *const Frame) -> u64 {
        let (t, f) = (&mut *t, &*f); let m = f.method;
        match interp::handler(t, m, f.pc.get()) { Some(h) => (*m.jit.load(Acquire)).entry(h).expect("обработчик без входа"), None => 0 }
    }
    fn ret(r: R<u64>) -> Ret { match r { Ok(v) => Ret { val: v, err: 0 }, Err(_) => Ret { val: 0, err: 1 } } }

    fn call(a: &mut Asm, f: u64) { a.imm(RAX, f); a.op(0, false, &[0xff], 2, D(RAX), 0, false); }
    fn cache() -> &'static Mutex<Cache> {
        CACHE.get_or_init(|| {
            let (x, w) = crate::os::code(SIZE); let (base, rw) = (x as u64, (w as u64).wrapping_sub(x as u64)); crate::os::commit(w, CHUNK); let mut a = Asm { b: vec![], at: base };
            // вход: rdi — Thread, rsi — регистры, rdx — кадр, rcx — адрес, r8 — флаг, r9 — куча
            a.raw(&[0x53, 0x55, 0x41, 0x54, 0x41, 0x55, 0x41, 0x56, 0x41, 0x57]); a.alui(true, SUB, D(RSP), 40);
            a.mov(true, T, RDI); a.mov(true, REGS, RSI); a.mov(true, FRAME, RDX); a.mov(true, WAKE_, 8); a.mov(true, HEAP, 9);
            a.raw(&[0xe8, 0, 0, 0, 0]); let from = a.b.len();
            a.alui(true, ADD, D(RSP), 40); a.raw(&[0x41, 0x5f, 0x41, 0x5e, 0x41, 0x5d, 0x41, 0x5c, 0x5d, 0x5b, 0xc3]);
            a.land(from); a.alui(true, SUB, D(RSP), 8); a.op(0, false, &[0xff], 4, D(RCX), 0, false);
            while a.b.len() % 16 != 0 { a.raw(&[0xcc]); }
            // несобранный метод: rdi — метод, rsi — аргументы
            let stub = a.here(); a.mov(true, RDX, RSI); a.mov(true, RSI, RDI); a.mov(true, RDI, T); a.alui(true, SUB, D(RSP), 8); call(&mut a, h_invoke as *const () as u64); a.alui(true, ADD, D(RSP), 8); a.raw(&[0xc3]);
            while a.b.len() % 16 != 0 { a.raw(&[0xcc]); }
            // исключение в теле метода
            let exc = a.here(); a.mov(true, RDI, T); a.mov(true, RSI, FRAME); call(&mut a, h_catch as *const () as u64); a.test(true, RAX, RAX); let no = a.jcc(E); a.op(0, false, &[0xff], 4, D(RAX), 0, false);
            a.land(no); a.imm(RDX, 1); a.alui(true, ADD, D(RSP), 8); a.raw(&[0xc3]);
            while a.b.len() % 64 != 0 { a.raw(&[0xcc]); }
            unsafe { std::ptr::copy_nonoverlapping(a.b.as_ptr(), w, a.b.len()) };
            ENTRY.store(base, Release); STUB.store(stub, Release);
            Mutex::new(Cache { base, rw, at: base + a.b.len() as u64, full: base + CHUNK as u64, stub, exc })
        })
    }
    pub fn stub() -> u64 { let s = STUB.load(Acquire); if s != 0 { return s } cache().lock().unwrap().stub }
    #[inline(always)]
    pub unsafe fn enter(t: &mut Thread, regs: *mut u32, f: &Frame, to: u64) -> Ret {
        let e: unsafe extern "sysv64" fn(*mut Thread, *mut u32, *const Frame, u64, *const std::sync::atomic::AtomicU8, *mut u8) -> Ret = std::mem::transmute(ENTRY.load(Relaxed)); e(t, regs, f, to, &WAKE, heap::base())
    }

    /// Где в структуре `Vec` лежит указатель на данные.
    fn vec_ptr() -> i32 { static P: OnceLock<i32> = OnceLock::new(); *P.get_or_init(|| { let mut v: Vec<&'static Method> = Vec::with_capacity(5); let p = v.as_mut_ptr() as usize; let w: [usize; 3] = unsafe { std::ptr::read(&v as *const _ as *const [usize; 3]) }; w.iter().position(|&x| x == p).unwrap() as i32 * 8 }) }

    enum To { Pc(usize), Here(usize) }
    /// Редкий путь: откуда пришли, какую команду выполнить, куда вернуться.
    struct Slow { from: Vec<usize>, pc: usize, back: To, late: bool }
    struct Tr { a: Asm, m: &'static Method, f: &'static DexFile, code: &'static [u16], pc: usize, len: usize, at: Vec<u32>, fix: Vec<(usize, usize)>, slow: Vec<Slow>, polls: Vec<(usize, usize, usize)>, tables: Vec<(usize, Vec<usize>)>, exc: u64, skip: bool }

    fn v(i: usize) -> Rm { M(REGS, i as i32 * 4) }
    impl Tr {
        fn u(&self, i: usize) -> usize { self.code[self.pc + i] as usize }
        fn s32(&self, i: usize) -> i32 { (self.u(i) | self.u(i + 1) << 16) as i32 }
        fn ld(&mut self, r: u8, i: usize) { self.a.load(false, r, v(i)) }
        fn st(&mut self, i: usize, r: u8) { self.a.store(false, v(i), r) }
        fn ldw(&mut self, r: u8, i: usize) { self.a.load(true, r, v(i)) }
        fn stw(&mut self, i: usize, r: u8) { self.a.store(true, v(i), r) }
        fn sse(&mut self, p: u8, op: u8, x: u8, m: Rm) { self.a.op(p, false, &[0x0f, op], x, m, 0, false) }
        /// Команда не справилась — выполнить её интерпретатором и продолжить со следующей.
        fn slow_if(&mut self, from: Vec<usize>) { let next = self.pc + self.len; self.slow.push(Slow { from, pc: self.pc, back: To::Pc(next), late: false }); }
        fn go(&mut self, pc: usize) { let j = self.a.jmp(); self.fix.push((j, pc)); }
        fn go_if(&mut self, cc: u8, pc: usize) { let j = self.a.jcc(cc); self.fix.push((j, pc)); }
        fn save_pc(&mut self) { self.a.movi(false, M(FRAME, F_PC), self.pc as i32) }
        /// Назад — только через проверку, не ждёт ли нас сборщик.
        fn target(&mut self, d: i32) -> usize { (self.pc as i64 + d as i64) as usize }
        fn poll(&mut self) { self.a.alui_b(CMP, M(WAKE_, 0), 0); let j = self.a.jcc(NE); let b = self.a.b.len(); self.polls.push((j, self.pc, b)); }
        /// Всю команду — интерпретатору, прямо здесь.
        fn step(&mut self, late: bool) {
            let f = if late { h_late as *const () as u64 } else { h_step as *const () as u64 };
            self.a.mov(true, RDI, T); self.a.mov(true, RSI, FRAME); self.a.imm(RDX, self.pc as u64); call(&mut self.a, f); self.check();
        }
        fn check(&mut self) { self.a.test(false, RDX, RDX); let e = self.exc; self.a.jcc_to(NE, e); }
        /// После вызова: результат в rax забирает следующая команда.
        fn result(&mut self) {
            let n = self.pc + self.len; let Some(&x) = self.code.get(n) else { return }; let d = (x >> 8) as usize;
            match x as u8 { 0x0a | 0x0c => self.st(d, RAX), 0x0b => self.stw(d, RAX), _ => return } self.skip = true;
        }
        fn step_res(&mut self, late: bool) { self.step(late); self.result(); }
        fn field(&self, i: usize) -> Option<&'static Field> { let p = self.f.fields[i].load(Acquire); if p.is_null() { None } else { Some(unsafe { &*p }) } }
        fn ready(c: &Class) -> bool { c.status.load(Acquire) == READY }

        fn iop(&mut self, op: u8) { // eax = eax op ecx; ошибки — через slow
            match op {
                0 => self.a.alu(false, ADD, RAX, D(RCX)), 1 => self.a.alu(false, SUB, RAX, D(RCX)), 2 => self.a.op(0, false, &[0x0f, 0xaf], RAX, D(RCX), 0, false),
                3 | 4 => { self.a.lea(false, RDX, M(RCX, 1)); self.a.alui(false, CMP, D(RDX), 1); let j = self.a.jcc(BE); self.slow_if(vec![j]); self.a.raw(&[0x99, 0xf7, 0xf9]); if op == 4 { self.a.mov(false, RAX, RDX); } }
                5 => self.a.alu(false, AND, RAX, D(RCX)), 6 => self.a.alu(false, OR, RAX, D(RCX)), 7 => self.a.alu(false, XOR, RAX, D(RCX)),
                8 => self.a.shcl(false, SHL, RAX), 9 => self.a.shcl(false, SAR, RAX), _ => self.a.shcl(false, SHR, RAX),
            }
        }
        fn lop(&mut self, op: u8) {
            match op {
                0 => self.a.alu(true, ADD, RAX, D(RCX)), 1 => self.a.alu(true, SUB, RAX, D(RCX)), 2 => self.a.op(0, true, &[0x0f, 0xaf], RAX, D(RCX), 0, false),
                3 | 4 => { self.a.lea(true, RDX, M(RCX, 1)); self.a.alui(true, CMP, D(RDX), 1); let j = self.a.jcc(BE); self.slow_if(vec![j]); self.a.raw(&[0x48, 0x99, 0x48, 0xf7, 0xf9]); if op == 4 { self.a.mov(true, RAX, RDX); } }
                5 => self.a.alu(true, AND, RAX, D(RCX)), 6 => self.a.alu(true, OR, RAX, D(RCX)), 7 => self.a.alu(true, XOR, RAX, D(RCX)),
                8 => self.a.shcl(true, SHL, RAX), 9 => self.a.shcl(true, SAR, RAX), _ => self.a.shcl(true, SHR, RAX),
            }
        }
        /// Арифметика `op` (0x90…0xaf) над a и b в d.
        fn math(&mut self, op: u8, d: usize, a: usize, b: usize) {
            match op {
                0x90..=0x9a => { self.ld(RAX, a); self.ld(RCX, b); self.iop(op - 0x90); self.st(d, RAX); }
                0x9b..=0xa5 => { self.ldw(RAX, a); if op >= 0xa3 { self.ld(RCX, b) } else { self.ldw(RCX, b) } self.lop(op - 0x9b); self.stw(d, RAX); }
                0xaa | 0xaf => self.step(false), // остаток от деления дробных
                _ => { let p = if op < 0xab { 0xf3 } else { 0xf2 }; let o = [0x58, 0x5c, 0x59, 0x5e][((op - 0xa6) % 5) as usize]; self.sse(p, 0x10, 0, v(a)); self.sse(p, o, 0, v(b)); self.sse(p, 0x11, 0, v(d)); }
            }
        }
        /// Массив в rax (уже адрес), номер в rcx; границы проверены.
        fn elem(&mut self) {
            let x = self.u(1); self.ld(RAX, x & 255); self.a.test(false, RAX, RAX); let n = self.a.jcc(E); self.ld(RCX, x >> 8); self.a.alu(true, ADD, RAX, D(HEAP)); self.a.alu(false, CMP, RCX, M(RAX, 8)); let b = self.a.jcc(AE); self.slow_if(vec![n, b]);
        }
        fn iff(&mut self, cc: u8) { let to = self.target(self.u(1) as i16 as i32); if to <= self.pc { let n = self.a.jcc(cc ^ 1); self.poll(); self.go(to); self.a.land(n); } else { self.go_if(cc, to); } }

        fn invoke(&mut self, kind: u8, range: bool) {
            let ins = self.u(0); let (a4, n) = (ins >> 8 & 15, ins >> 12); let l = self.u(2);
            let p = self.f.methods[self.u(1)].load(Acquire); if p.is_null() { self.step_res(true); return }
            let x: &'static Method = unsafe { &*p }; let iface = x.class().is_interface();
            // что вызывать: известный метод, ячейка таблицы или поиск по интерфейсу
            enum W { Is(&'static Method), Table(u32), Iface }
            let last = |m: &'static Method| m.access & (ACC_FINAL | ACC_PRIVATE) != 0 || m.class().access & ACC_FINAL != 0;
            let w = match kind {
                0 | 4 => if iface { W::Iface } else if x.vindex == NO_INDEX || last(x) { W::Is(x) } else { W::Table(x.vindex) },
                1 => if iface { if x.is_abstract() { self.step_res(false); return } W::Is(x) } else if x.vindex != NO_INDEX { W::Is(self.m.class().sup.unwrap().vtable[x.vindex as usize]) } else { W::Is(x) },
                2 => { if std::ptr::eq(x.class(), known().string) && x.is_ctor() { self.step_res(false); return } W::Is(x) }
                _ => { if !Self::ready(x.class()) { self.step_res(true); return } W::Is(x) }
            };
            if let W::Is(m) = w { if m.is_abstract() { self.step_res(false); return } }
            let arg = |i: usize| if range { l + i } else if i == 4 { a4 } else { l >> (4 * i) & 15 };
            let mut bad = vec![];
            if kind != 3 { self.ld(RAX, arg(0)); self.a.test(false, RAX, RAX); bad.push(self.a.jcc(E)); }
            if let W::Is(m) = w {
                // пустой метод (Object.<init>) — звать нечего
                if m.access & (ACC_NATIVE | ACC_SYNCHRONIZED) == 0 && !m.insns.is_null() && unsafe { *m.insns } == 0x0e { self.slow.push(Slow { from: bad, pc: self.pc, back: To::Pc(self.pc + 3), late: false }); return }
                if self.inline(m, &arg, &mut bad) { let b = self.a.b.len(); self.slow.push(Slow { from: bad, pc: self.pc, back: To::Here(b), late: false }); self.result(); return }
            }
            match w {
                W::Is(m) => self.a.imm(RDI, m as *const _ as u64),
                _ => {
                    // класс объекта
                    self.a.load(false, RAX, X(HEAP, RAX, 0, 0)); self.a.load(true, RCX, X(HEAP, RAX, 0, known().c_native as i32));
                    if let W::Table(i) = w { self.a.load(true, RDI, M(RCX, offset_of!(Class, vtable) as i32 + vec_ptr())); self.a.load(true, RDI, M(RDI, i as i32 * 8)); }
                    else {
                        let b = x as *const _ as usize; let k = (b >> 4 ^ b >> 11) & (ICACHE - 1);
                        self.a.mov(true, RDX, RCX); self.a.sh(true, SHR, RDX, 5); self.a.alui(false, XOR, D(RDX), k as i32); self.a.alui(false, AND, D(RDX), ICACHE as i32 - 1); self.a.lea(true, RDX, X(RDX, RDX, 1, 0)); self.a.sh(true, SHL, RDX, 3);
                        self.a.alu(true, ADD, RDX, th(offset_of!(Thread, icache))); self.a.imm(RSI, b as u64);
                        self.a.alu(true, CMP, RCX, M(RDX, 0)); bad.push(self.a.jcc(NE)); self.a.alu(true, CMP, RSI, M(RDX, 8)); bad.push(self.a.jcc(NE)); self.a.load(true, RDI, M(RDX, 16));
                    }
                }
            }
            if range { self.a.lea(true, RSI, v(l)) } else { for i in 0..n { self.ld(RAX, arg(i)); self.a.store(false, M(RSP, BUF + i as i32 * 4), RAX); } self.a.lea(true, RSI, M(RSP, BUF)); }
            self.save_pc(); self.a.op(0, false, &[0xff], 2, M(RDI, offset_of!(Method, fast) as i32), 0, false); self.check();
            let b = self.a.b.len(); self.slow.push(Slow { from: bad, pc: self.pc, back: To::Here(b), late: false }); self.result();
        }
        /// Короткие методы — на месте; результат в rax, несправившиеся случаи — в `bad`.
        fn inline(&mut self, m: &'static Method, arg: &dyn Fn(usize) -> usize, bad: &mut Vec<usize>) -> bool {
            if m.insns.is_null() {
                if std::ptr::eq(m.class(), known().string) && sym_name(m.name) == b"charAt" {
                    self.ld(RAX, arg(0)); self.a.alu(true, ADD, RAX, D(HEAP)); self.ld(RCX, arg(1)); self.a.load(false, RDX, M(RAX, 8)); self.a.sh(false, SHR, RDX, 1); self.a.alu(false, CMP, RCX, D(RDX)); bad.push(self.a.jcc(AE));
                    self.a.op(0, false, &[0xf6], 0, M(RAX, 8), 1, false); self.a.raw(&[1]); let wide = self.a.jcc(NE);
                    self.a.load_sz(0, RAX, X(RAX, RCX, 0, STR_DATA as i32)); let end = self.a.jmp(); self.a.land(wide); self.a.load_sz(1, RAX, X(RAX, RCX, 1, STR_DATA as i32)); self.a.land(end); return true
                }
                return false
            }
            if m.access & ACC_SYNCHRONIZED != 0 || m.insns.is_null() || m.is_static() { return false }
            // `return this.поле`
            let c = unsafe { std::slice::from_raw_parts(m.insns, m.insns_len as usize) }; let this = (m.registers - m.ins) as usize;
            if c.len() == 3 && (0x52..=0x58).contains(&(c[0] as u8)) && (c[0] >> 12) as usize == this && matches!(c[2] as u8, 0x0f | 0x10 | 0x11) && c[2] >> 8 == c[0] >> 8 & 15 && (c[0] as u8 == 0x53) == (c[2] as u8 == 0x10) {
                let Some(f) = m.class().dex else { return false }; let p = f.fields[c[1] as usize].load(Acquire); if p.is_null() { return false } let p = unsafe { &*p };
                self.ld(RAX, arg(0)); self.read(c[0] as u8 - 0x52, X(HEAP, RAX, 0, p.off() as i32)); return true
            }
            false
        }
        /// Поле вида k (0 int, 1 wide, 2 ссылка, 3 boolean, 4 byte, 5 char, 6 short) → rax.
        fn read(&mut self, k: u8, m: Rm) { match k { 0 | 2 => self.a.load(false, RAX, m), 1 => self.a.load(true, RAX, m), 3 => self.a.load_sz(0, RAX, m), 4 => self.a.load_sx(0, false, RAX, m), 5 => self.a.load_sz(1, RAX, m), _ => self.a.load_sx(1, false, RAX, m) } }
        fn write(&mut self, k: u8, m: Rm, r: u8) { self.a.store_sz(match k { 0 | 2 => 2, 1 => 3, 3 | 4 => 0, _ => 1 }, m, r) }
        fn fence(&mut self) { self.a.raw(&[0x0f, 0xae, 0xf0]) }

        fn one(&mut self) -> bool {
            let ins = self.u(0); let op = ins as u8; let (a8, a4, b4) = (ins >> 8, ins >> 8 & 15, ins >> 12);
            match op {
                0x00 => {}
                0x01 | 0x07 => { self.ld(RAX, b4); self.st(a4, RAX) } 0x02 | 0x08 => { self.ld(RAX, self.u(1)); self.st(a8, RAX) } 0x03 | 0x09 => { self.ld(RAX, self.u(2)); self.st(self.u(1), RAX) }
                0x04 => { self.ldw(RAX, b4); self.stw(a4, RAX) } 0x05 => { self.ldw(RAX, self.u(1)); self.stw(a8, RAX) } 0x06 => { self.ldw(RAX, self.u(2)); self.stw(self.u(1), RAX) }
                0x0a..=0x0c => return false, // результат без вызова прямо перед ним: такого кода не бывает
                0x0d => { self.a.load(false, RAX, th(EXC)); self.a.movi(false, th(EXC), 0); self.st(a8, RAX) }
                0x0e | 0x0f | 0x10 | 0x11 => { match op { 0x0e => self.a.imm(RAX, 0), 0x10 => self.ldw(RAX, a8), _ => self.ld(RAX, a8) } self.a.imm(RDX, 0); self.a.alui(true, ADD, D(RSP), 8); self.a.raw(&[0xc3]); }
                0x12 => self.a.movi(false, v(a4), (ins as i16 >> 12) as i32), 0x13 => self.a.movi(false, v(a8), self.u(1) as i16 as i32), 0x14 => self.a.movi(false, v(a8), self.s32(1)), 0x15 => self.a.movi(false, v(a8), (self.u(1) << 16) as i32),
                0x16 => self.a.movi(true, v(a8), self.u(1) as i16 as i32), 0x17 => self.a.movi(true, v(a8), self.s32(1)),
                0x18 => { self.a.imm(RAX, self.s32(1) as u32 as u64 | (self.s32(3) as u32 as u64) << 32); self.stw(a8, RAX) } 0x19 => { self.a.imm(RAX, (self.u(1) as u64) << 48); self.stw(a8, RAX) }
                0x1a | 0x1b => { let i = if op == 0x1a { self.u(1) } else { self.s32(1) as u32 as usize }; let s = self.f.strings[i].load(Acquire); if s == 0 { self.step(true) } else { self.a.movi(false, v(a8), s as i32) } }
                0x1c => { let c = self.f.types[self.u(1)].load(Acquire); if c.is_null() { self.step(true) } else { self.a.movi(false, v(a8), unsafe { &*c }.mirror() as i32) } }
                0x1f | 0x20 => {
                    let c = self.f.types[self.u(1)].load(Acquire); if c.is_null() { self.step(true); return true } let c = unsafe { &*c }; let cast = op == 0x1f;
                    self.ld(RDI, if cast { a8 } else { b4 }); if !cast { self.a.alu(false, XOR, RAX, D(RAX)); } self.a.test(false, RDI, RDI); let null = self.a.jcc(E);
                    if !cast { self.a.imm(RAX, 1); } self.a.op(0, false, &[0x81], CMP, X(HEAP, RDI, 0, 0), 4, false); self.a.raw(&c.mirror().to_le_bytes()); let same = self.a.jcc(E);
                    self.a.imm(RSI, c as *const _ as u64); call(&mut self.a, h_is as *const () as u64); if cast { self.a.test(false, RAX, RAX); let j = self.a.jcc(E); self.slow_if(vec![j]); }
                    self.a.land(null); self.a.land(same); if !cast { self.st(a4, RAX) }
                }
                0x21 => { self.ld(RAX, b4); self.a.test(false, RAX, RAX); let j = self.a.jcc(E); self.slow_if(vec![j]); self.a.load(false, RAX, X(HEAP, RAX, 0, 8)); self.st(a4, RAX) }
                0x22 => {
                    let c = self.f.types[self.u(1)].load(Acquire); if c.is_null() || !Self::ready(unsafe { &*c }) { self.step(true); return true } let k = unsafe { &*c };
                    if k.access & (ACC_ABSTRACT | ACC_INTERFACE) != 0 || std::ptr::eq(k, known().string) { self.step(false); return true }
                    self.save_pc(); self.a.mov(true, RDI, T); self.a.imm(RSI, c as u64); call(&mut self.a, h_new as *const () as u64); self.check(); self.st(a8, RAX)
                }
                0x1d | 0x1e | 0x23 | 0x26 | 0xfe | 0xff => self.step(false),
                0x24 | 0x25 | 0xfa..=0xfd => self.step_res(false),
                0x27 => self.step(false), // всегда кончается исключением
                0x28 | 0x29 | 0x2a => { let d = match op { 0x28 => ins as i16 as i32 >> 8, 0x29 => self.u(1) as i16 as i32, _ => self.s32(1) }; let to = self.target(d); if d <= 0 { self.poll(); } self.go(to) }
                0x2b | 0x2c => {
                    let p = (self.pc as i64 + self.s32(1) as i64) as usize; let c = self.code; let n = c[p + 1] as usize; let w = |i: usize| (c[i] as u32 | (c[i + 1] as u32) << 16) as i32; let next = self.pc + 3;
                    if n > 0 && (0..n).any(|i| w(p + if op == 0x2b { 4 + i * 2 } else { 2 + n * 2 + i * 2 }) <= 0) { self.poll(); } self.ld(RAX, a8);
                    if op == 0x2b {
                        if n == 0 { return true } let first = w(p + 2); if first != 0 { self.a.alui(false, SUB, D(RAX), first); } self.a.alui(false, CMP, D(RAX), n as i32); self.go_if(AE, next);
                        self.a.raw(&[0x48, 0x8d, 0x0d, 0, 0, 0, 0]); let at = self.a.b.len(); self.a.load_sx(2, true, RAX, X(RCX, RAX, 2, 0)); self.a.alu(true, ADD, RAX, D(RCX)); self.a.op(0, false, &[0xff], 4, D(RAX), 0, false);
                        let pc = self.pc; self.tables.push((at, (0..n).map(|i| (pc as i64 + w(p + 4 + i * 2) as i64) as usize).collect()));
                    } else { let k: Vec<(i32, usize)> = (0..n).map(|i| (w(p + 2 + i * 2), (self.pc as i64 + w(p + 2 + n * 2 + i * 2) as i64) as usize)).collect(); self.sparse(&k, next); }
                }
                0x2d..=0x30 => {
                    let x = self.u(1); let (a, b) = (x & 255, x >> 8); let p = if op < 0x2f { 0xf3 } else { 0xf2 }; let c = if op < 0x2f { 0 } else { 0x66 }; let less = op == 0x2d || op == 0x2f; let (l, r) = if less { (a, b) } else { (b, a) };
                    self.sse(p, 0x10, 0, v(l)); self.sse(c, 0x2e, 0, v(r)); self.a.raw(&[0x0f, 0x97, 0xc0, 0x0f, 0x92, 0xc1]); self.diff(less); self.st(a8, RAX)
                }
                0x31 => { let x = self.u(1); self.ldw(RAX, x & 255); self.a.alu(true, CMP, RAX, v(x >> 8)); self.a.raw(&[0x0f, 0x9f, 0xc0, 0x0f, 0x9c, 0xc1]); self.diff(true); self.st(a8, RAX) }
                0x32..=0x37 => { self.ld(RAX, a4); self.a.alu(false, CMP, RAX, v(b4)); self.iff([E, NE, L, GE, G, LE][op as usize - 0x32]) }
                0x38..=0x3d => { self.a.alui(false, CMP, v(a8), 0); self.iff([E, NE, L, GE, G, LE][op as usize - 0x38]) }
                0x44..=0x4a => { self.elem(); let k = op - 0x44; self.read(k, X(RAX, RCX, [2, 3, 2, 0, 0, 1, 1][k as usize], ARRAY_DATA as i32)); if k == 1 { self.stw(a8, RAX) } else { self.st(a8, RAX) } }
                0x4b..=0x51 => {
                    self.elem(); let k = op - 0x4b;
                    if k == 2 {
                        self.ld(RDX, a8); self.a.test(false, RDX, RDX); let zero = self.a.jcc(E); let cn = known().c_native as i32;
                        self.a.load(false, RSI, M(RAX, 0)); self.a.load(true, RSI, X(HEAP, RSI, 0, cn)); self.a.load(true, RSI, M(RSI, offset_of!(Class, elem) as i32));
                        self.a.load(false, RDI, X(HEAP, RDX, 0, 0)); self.a.alu(true, CMP, RSI, X(HEAP, RDI, 0, cn)); let same = self.a.jcc(E);
                        self.a.imm(RDI, known().object as *const _ as u64); self.a.alu(true, CMP, RSI, D(RDI)); let j = self.a.jcc(NE); self.slow_if(vec![j]); self.a.land(zero); self.a.land(same);
                    } else if k == 1 { self.ldw(RDX, a8) } else { self.ld(RDX, a8) }
                    self.write(k, X(RAX, RCX, [2, 3, 2, 0, 0, 1, 1][k as usize], ARRAY_DATA as i32), RDX)
                }
                0x52..=0x5f => {
                    let Some(f) = self.field(self.u(1)) else { self.step(true); return true }; let get = op < 0x59; let k = if get { op - 0x52 } else { op - 0x59 };
                    self.ld(RCX, b4); self.a.test(false, RCX, RCX); let j = self.a.jcc(E); self.slow_if(vec![j]); let at = X(HEAP, RCX, 0, f.off() as i32);
                    if get { self.read(k, at); if k == 1 { self.stw(a4, RAX) } else { self.st(a4, RAX) } } else { if k == 1 { self.ldw(RAX, a4) } else { self.ld(RAX, a4) } self.write(k, at, RAX); if f.volatile() { self.fence() } }
                }
                0x60..=0x6d => {
                    let Some(f) = self.field(self.u(1)) else { self.step(true); return true }; if !Self::ready(f.class()) { self.step(true); return true } let get = op < 0x67; let k = if get { op - 0x60 } else { op - 0x67 };
                    self.a.imm(RCX, f.class().mirror() as u64); let at = X(HEAP, RCX, 0, f.off() as i32);
                    if get { self.read(k, at); if k == 1 { self.stw(a8, RAX) } else { self.st(a8, RAX) } } else { if k == 1 { self.ldw(RAX, a8) } else { self.ld(RAX, a8) } self.write(k, at, RAX); if f.volatile() { self.fence() } }
                }
                0x6e..=0x72 => self.invoke(op - 0x6e, false), 0x74..=0x78 => self.invoke(op - 0x74, true),
                0x7b => { self.ld(RAX, b4); self.a.neg(false, RAX); self.st(a4, RAX) } 0x7c => { self.ld(RAX, b4); self.a.not(false, RAX); self.st(a4, RAX) }
                0x7d => { self.ldw(RAX, b4); self.a.neg(true, RAX); self.stw(a4, RAX) } 0x7e => { self.ldw(RAX, b4); self.a.not(true, RAX); self.stw(a4, RAX) }
                0x7f => { self.ld(RAX, b4); self.a.alui(false, XOR, D(RAX), i32::MIN); self.st(a4, RAX) } 0x80 => { self.ldw(RAX, b4); self.a.op(0, true, &[0x0f, 0xba], 7, D(RAX), 1, false); self.a.raw(&[63]); self.stw(a4, RAX) }
                0x81 => { self.a.load_sx(2, true, RAX, v(b4)); self.stw(a4, RAX) } 0x84 => { self.ld(RAX, b4); self.st(a4, RAX) }
                0x82 | 0x83 | 0x85 | 0x86 => { let (p, w) = (if op & 1 == 0 && op == 0x82 || op == 0x85 { 0xf3 } else { 0xf2 }, op >= 0x85); self.sse(0, 0x57, 0, D(0)); self.a.op(p, w, &[0x0f, 0x2a], 0, v(b4), 0, false); self.sse(p, 0x11, 0, v(a4)) }
                0x87 | 0x88 | 0x8a | 0x8b => {
                    let (p, w) = (if op < 0x8a { 0xf3 } else { 0xf2 }, op == 0x88 || op == 0x8b); self.a.op(p, w, &[0x0f, 0x2c], RAX, v(b4), 0, false);
                    // «не влезло» и NaN: процессор отвечает наименьшим числом, Java — своим
                    if w { self.a.imm(RCX, 1 << 63); self.a.alu(true, CMP, RAX, D(RCX)) } else { self.a.alui(false, CMP, D(RAX), i32::MIN) } let j = self.a.jcc(E); self.slow_if(vec![j]); if w { self.stw(a4, RAX) } else { self.st(a4, RAX) }
                }
                0x89 => { self.sse(0xf3, 0x5a, 0, v(b4)); self.sse(0xf2, 0x11, 0, v(a4)) } 0x8c => { self.sse(0xf2, 0x5a, 0, v(b4)); self.sse(0xf3, 0x11, 0, v(a4)) }
                0x8d => { self.a.load_sx(0, false, RAX, v(b4)); self.st(a4, RAX) } 0x8e => { self.a.load_sz(1, RAX, v(b4)); self.st(a4, RAX) } 0x8f => { self.a.load_sx(1, false, RAX, v(b4)); self.st(a4, RAX) }
                0x90..=0xaf => { let x = self.u(1); self.math(op, a8, x & 255, x >> 8) } 0xb0..=0xcf => self.math(op - 0x20, a4, a4, b4),
                0xd0..=0xe2 => {
                    let (d, s, k, o) = if op < 0xd8 { (a4, b4, self.u(1) as i16 as i32, op - 0xd0) } else { let x = self.u(1); (a8, x & 255, (x as i16 >> 8) as i32, op - 0xd8) };
                    match o {
                        0 => { self.ld(RAX, s); if k != 0 { self.a.alui(false, ADD, D(RAX), k) } } 1 => { self.a.imm(RAX, k as u32 as u64); self.a.alu(false, SUB, RAX, v(s)) } 2 => { self.a.op(0, false, &[0x69], RAX, v(s), 4, false); self.a.raw(&k.to_le_bytes()) }
                        3 | 4 => { if k == 0 || k == -1 { self.step(false); return true } self.ld(RAX, s); self.a.imm(RCX, k as u32 as u64); self.a.raw(&[0x99, 0xf7, 0xf9]); if o == 4 { self.a.mov(false, RAX, RDX) } }
                        5 | 6 | 7 => { self.ld(RAX, s); self.a.alui(false, [AND, OR, XOR][o as usize - 5], D(RAX), k) } _ => { self.ld(RAX, s); self.a.sh(false, [SHL, SAR, SHR][o as usize - 8], RAX, (k & 31) as u8) }
                    }
                    self.st(d, RAX)
                }
                _ => self.step(false),
            }
            true
        }
        /// eax = al - cl (или наоборот).
        fn diff(&mut self, ac: bool) { self.a.raw(&[0x0f, 0xb6, 0xc0, 0x0f, 0xb6, 0xc9]); if ac { self.a.alu(false, SUB, RAX, D(RCX)) } else { self.a.alu(false, SUB, RCX, D(RAX)); self.a.mov(false, RAX, RCX) } }
        fn sparse(&mut self, k: &[(i32, usize)], no: usize) {
            if k.len() <= 4 { for &(x, to) in k { self.a.alui(false, CMP, D(RAX), x); self.go_if(E, to); } self.go(no); return }
            let h = k.len() / 2; self.a.alui(false, CMP, D(RAX), k[h].0); let r = self.a.jcc(GE); self.sparse(&k[..h], no); self.a.land(r); self.sparse(&k[h..], no);
        }
    }

    pub fn compile(m: &'static Method) -> Option<Code> {
        let f = m.class().dex?; if m.insns.is_null() || m.insns_len > TOO_BIG { return None } let code = unsafe { std::slice::from_raw_parts(m.insns, m.insns_len as usize) };
        // какие адреса — начала команд, и в какие можно войти
        let mut starts = vec![]; let mut enter = vec![]; let mut pc = 0;
        while pc < code.len() {
            let n = insn::width(code, pc)?.max(1); let (w, op) = (code[pc], code[pc] as u8); if matches!(w, 0x100 | 0x200 | 0x300) { pc += n; continue } starts.push((pc, n));
            let s32 = |i: usize| (code[pc + i] as u32 | (code[pc + i + 1] as u32) << 16) as i32; let mut to = |d: i32| if d <= 0 { enter.push((pc as i64 + d as i64) as usize) };
            match op { 0x28 => to(w as i16 as i32 >> 8), 0x29 => to(code[pc + 1] as i16 as i32), 0x2a => to(s32(1)), 0x32..=0x3d => to(code[pc + 1] as i16 as i32), _ => {} }
            pc += n;
        }
        if m.tries != 0 { for y in &f.dex.code(m.code_off).ok()?.tries { enter.extend(y.catches.iter().map(|x| x.1 as usize)); enter.extend(y.catch_all.map(|x| x as usize)); } }
        let g = cache(); let mut g = g.lock().unwrap(); if g.at + (1 << 20) > g.base + SIZE as u64 { return None } let (base, exc, stub) = (g.at, g.exc, g.stub);
        let mut t = Tr { a: Asm { b: Vec::with_capacity(code.len() * 24 + 256), at: base }, m, f, code, pc: 0, len: 0, at: vec![u32::MAX; code.len() + 1], fix: vec![], slow: vec![], polls: vec![], tables: vec![], exc, skip: false };
        // ---- пролог для вызова из готового кода: rdi — метод, rsi — аргументы ----
        let (n, ins) = (m.registers as i32, m.ins as i32); const S: i32 = 72; const FR: i32 = 32; const { assert!(size_of::<Frame>() <= 32) };
        t.a.alui_b(CMP, M(WAKE_, 0), 0); t.a.jcc_to(NE, stub); t.a.alui(false, CMP, th(DEPTH), MAX_DEPTH as i32 - 1); t.a.jcc_to(AE, stub);
        t.a.load(true, RAX, th(TOP)); t.a.lea(true, RCX, M(RAX, n * 4)); t.a.alu(true, CMP, RCX, th(LIMIT)); t.a.jcc_to(A, stub);
        t.a.raw(&[0x53, 0x41, 0x54]); t.a.alui(true, SUB, D(RSP), S); t.a.alui(false, ADD, th(DEPTH), 1); t.a.mov(true, REGS, RAX); t.a.store(true, th(TOP), RCX);
        t.a.lea(true, FRAME, M(RSP, FR)); t.a.store(true, M(FRAME, F_M), RDI); t.a.movi(false, M(FRAME, F_PC), 0); t.a.load(true, RDX, th(TFRAME)); t.a.store(true, M(FRAME, F_PREV), RDX); t.a.store(true, M(FRAME, F_REGS), REGS); t.a.store(true, th(TFRAME), FRAME);
        let z = n - ins;
        if z > 0 { t.a.alu(false, XOR, RAX, D(RAX)); if z <= 40 { let mut i = 0; while i + 2 <= z { t.a.store(true, v(i as usize), RAX); i += 2; } if i < z { t.a.store(false, v(i as usize), RAX); } } else { t.a.imm(RCX, z as u64); t.a.mov(true, RDI, REGS); t.a.raw(&[0xf3, 0xab]); } }
        for i in 0..ins { t.a.load(false, RAX, M(RSI, i * 4)); t.a.store(false, v((z + i) as usize), RAX); }
        t.a.raw(&[0xe8, 0, 0, 0, 0]); let body_call = t.a.b.len();
        t.a.load(true, RCX, M(FRAME, F_PREV)); t.a.store(true, th(TFRAME), RCX); t.a.store(true, th(TOP), REGS); t.a.alui(false, SUB, th(DEPTH), 1); t.a.alui(true, ADD, D(RSP), S); t.a.raw(&[0x41, 0x5c, 0x5b, 0xc3]);
        while t.a.b.len() % 16 != 0 { t.a.raw(&[0xcc]); }
        // ---- тело ----
        t.a.land(body_call); t.a.alui(true, SUB, D(RSP), 8); let body = t.a.here();
        for &(pc, n) in &starts {
            t.at[pc] = t.a.b.len() as u32; if std::mem::take(&mut t.skip) { continue } t.pc = pc; t.len = n;
            if !t.one() { return None }
        }
        t.a.raw(&[0x0f, 0x0b]);
        // ---- редкие пути ----
        for s in std::mem::take(&mut t.slow) {
            if s.from.is_empty() { continue } for j in s.from { t.a.land(j); } t.pc = s.pc; t.step(s.late); let j = t.a.jmp();
            match s.back { To::Pc(p) => t.fix.push((j, p)), To::Here(b) => { let d = b as i32 - j as i32; t.a.b[j - 4..j].copy_from_slice(&d.to_le_bytes()); } }
        }
        for (j, pc, b) in std::mem::take(&mut t.polls) { t.a.land(j); t.pc = pc; t.save_pc(); t.a.mov(true, RDI, T); call(&mut t.a, h_poll as *const () as u64); let j = t.a.jmp(); let d = b as i32 - j as i32; t.a.b[j - 4..j].copy_from_slice(&d.to_le_bytes()); }
        for (at, v) in std::mem::take(&mut t.tables) {
            while t.a.b.len() % 4 != 0 { t.a.raw(&[0xcc]); } let here = t.a.b.len(); let d = here as i32 - at as i32; t.a.b[at - 4..at].copy_from_slice(&d.to_le_bytes());
            for p in v { let x = *t.at.get(p)?; if x == u32::MAX { return None } let d = x as i32 - here as i32; t.a.raw(&d.to_le_bytes()); }
        }
        for (j, pc) in std::mem::take(&mut t.fix) { let x = *t.at.get(pc)?; if x == u32::MAX { return None } let d = x as i32 - j as i32; t.a.b[j - 4..j].copy_from_slice(&d.to_le_bytes()); }
        enter.sort_unstable(); enter.dedup(); let mut at = Vec::with_capacity(enter.len());
        for pc in enter { let x = *t.at.get(pc)?; if x == u32::MAX { return None } at.push((pc as u32, base + x as u64)); }
        while t.a.b.len() % 16 != 0 { t.a.raw(&[0xcc]); }
        let n = t.a.b.len() as u64; if g.at + n > g.base + SIZE as u64 { return None }
        while g.at + n > g.full { crate::os::commit((g.full.wrapping_add(g.rw)) as *mut u8, CHUNK); g.full += CHUNK as u64; }
        unsafe { std::ptr::copy_nonoverlapping(t.a.b.as_ptr(), base.wrapping_add(g.rw) as *mut u8, n as usize) }; g.at += n; STATS[2].fetch_add(n, Relaxed);
        Some(Code { body, fast: base, at })
    }
}
