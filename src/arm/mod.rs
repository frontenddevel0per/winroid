//! Нативные библиотеки приложения: код ARM64 на любом процессоре.
//!
//! Внутри работают настоящие `linker64` и bionic: они сами грузят библиотеки, заводят потоки и память, а мы для них —
//! ядро Linux (`sys.rs`). Функции Android (`liblog`, `libandroid`…) и JNI — переходы к нам, `svc #номер`.
#[cfg(target_arch = "x86_64")]
pub(crate) mod asm;
pub mod cpu;
pub mod elf;
#[cfg(target_arch = "x86_64")]
pub mod jit;
pub mod jni;
pub mod libs;
pub mod mem;
mod signal;
mod simd;
pub mod sys;
#[cfg(all(test, target_arch = "aarch64", target_os = "macos"))]
mod verify;
#[cfg(all(test, target_arch = "x86_64"))]
mod verify_jit;

use crate::posix::{self, E};
use cpu::{Cpu, Ev};
use std::{cell::Cell, sync::{atomic::{AtomicU32, Ordering::*}, Mutex, OnceLock}};

/// Поток нативного кода.
#[derive(Default)]
pub struct Guest {
    pub cpu: Cpu, pub tid: u32, pub clear_tid: u64, pub mask: u64, pub altstack: [u64; 3], pub name: String,
    /// Новый поток не запускать, а отдать тому, кто его заказал (`adopt`)
    keep: bool, child: Option<Box<Guest>>,
    /// Поток начат из Java, а не нативным кодом
    pub java: bool, pub jni: jni::Jni,
    /// Номер функции, которую сейчас выполняем
    pub called: u32,
    #[cfg(target_arch = "x86_64")]
    table: Option<jit::Table>,
}
#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Stop { Park, Return, Exit }

pub type Host = fn(&mut Guest);
/// Номера переходов: 1 — остановиться, 2 — конец вызова, дальше — функции из `add`.
static HOSTS: Mutex<Vec<(String, Host)>> = Mutex::new(vec![]);
static TABLE: OnceLock<Vec<(String, Host)>> = OnceLock::new();
const FIRST: u32 = 16;
/// Завести функцию на нашей стороне; возвращает номер для `svc`.
pub fn add(name: &str, f: Host) -> u32 { let mut h = HOSTS.lock().unwrap(); h.push((name.into(), f)); FIRST + h.len() as u32 - 1 }

struct Boot { park: u64, ret: u64, got: Vec<u64> }
static BOOT: OnceLock<Boot> = OnceLock::new();
static FACTORY: Mutex<Option<Box<Guest>>> = Mutex::new(None);
const IMPORTS: [&str; 9] = ["__libc_init", "dlopen", "dlsym", "dlerror", "dlclose", "pthread_create", "malloc", "free", "vsnprintf"];
fn import(n: &str) -> u64 { BOOT.get().unwrap().got[IMPORTS.iter().position(|x| *x == n).unwrap()] }

thread_local!(static ME: Cell<*mut Guest> = const { Cell::new(std::ptr::null_mut()) });
pub fn current() -> Option<&'static mut Guest> { let p = ME.get(); if p.is_null() { None } else { Some(unsafe { &mut *p }) } }

pub fn trace() -> bool { static T: OnceLock<bool> = OnceLock::new(); *T.get_or_init(|| std::env::var_os("WR_ARM_TRACE").is_some()) }
/// Код по этим адресам сменился.
pub fn code_changed(_a: u64, _n: u64) { #[cfg(target_arch = "x86_64")] jit::changed(_a, _n) }

/// Нативный код упал. У переведённого кода нет сведений о стеке, и Windows, разбирая исключение, ходит по кругу и жжёт ядро
/// вместо того, чтобы закрыть процесс, — закрываем сами, записав, где это случилось.
#[cfg(windows)]
fn catch_crashes() {
    use windows_sys::Win32::{Foundation::*, System::{Diagnostics::Debug::*, Threading::*}};
    unsafe extern "system" fn crash(e: *mut EXCEPTION_POINTERS) -> i32 {
        let r = unsafe { &*(*e).ExceptionRecord }; let code = r.ExceptionCode;
        if ![EXCEPTION_ACCESS_VIOLATION, EXCEPTION_ILLEGAL_INSTRUCTION, EXCEPTION_PRIV_INSTRUCTION, EXCEPTION_IN_PAGE_ERROR].contains(&code) { return EXCEPTION_CONTINUE_SEARCH }
        if foreign(r.ExceptionAddress) { return EXCEPTION_CONTINUE_SEARCH } // видеодрайвер бывает ловит свои сбои сам; не поймал — `last`
        unsafe { report(e, code) }
    }
    unsafe extern "system" fn last(e: *const EXCEPTION_POINTERS) -> i32 { unsafe { report(e as *mut _, (*(*e).ExceptionRecord).ExceptionCode) } }
    /// Код чужой библиотеки (не нашей программы и не переведённый код приложения — у того библиотеки нет).
    fn foreign(at: *const std::ffi::c_void) -> bool {
        use windows_sys::Win32::System::LibraryLoader::*; let mut m = std::ptr::null_mut();
        unsafe { GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, at as *const u16, &mut m) != 0 && m != GetModuleHandleW(std::ptr::null()) }
    }
    unsafe fn report(e: *mut EXCEPTION_POINTERS, code: i32) -> i32 {
        static ONCE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false); let r = unsafe { &*(*e).ExceptionRecord };
        if !ONCE.swap(true, SeqCst) {
            eprintln!("падение {code:x} в {:p}, адрес {:x}", r.ExceptionAddress, r.ExceptionInformation[1]);
            if let Some(g) = current() { eprintln!("нативный код, pc {:x}, tp {:x}, регистры {:x?}", g.cpu.pc, g.cpu.tpidr, g.cpu.x); eprintln!("{}", where_am_i(g)) }
        }
        unsafe { TerminateProcess(GetCurrentProcess(), code as u32); } EXCEPTION_CONTINUE_SEARCH
    }
    unsafe { AddVectoredExceptionHandler(1, Some(crash)); SetUnhandledExceptionFilter(Some(last)); }
}

impl Guest {
    /// Работать, пока код не остановится сам.
    pub fn run(&mut self) -> Stop {
        loop {
            #[cfg(target_arch = "x86_64")]
            if jit::on() { jit::run(&mut self.cpu, self.table.get_or_insert_with(jit::Table::new)); }
            let i = unsafe { *(self.cpu.pc as *const u32) };
            match self.cpu.exec(i) {
                Ev::Next => self.cpu.pc += 4, Ev::Jump => {}
                Ev::Svc(0) => { self.cpu.pc += 4; if let Some(s) = sys::call(self) { return s } }
                Ev::Svc(1) => { self.cpu.pc += 4; return Stop::Park } Ev::Svc(2) => return Stop::Return,
                Ev::Svc(n) if n >= jni::FIRST => { self.cpu.pc += 4; jni::call(self, n - jni::FIRST) }
                Ev::Svc(n) => { self.cpu.pc += 4; self.called = n - FIRST; let t = TABLE.get().unwrap(); let Some(h) = t.get((n - FIRST) as usize) else { self.die(&format!("переход {n}")) }; if trace() { eprintln!("[{}] {} ({:x}, {:x}, {:x}, {:x})", self.tid, h.0, self.cpu.x[0], self.cpu.x[1], self.cpu.x[2], self.cpu.x[3]); } h.1(self); }
                Ev::Brk(n) => self.die(&format!("brk {n}")), Ev::Undef => self.die(&format!("нет инструкции {i:08x}")),
            }
        }
    }
    /// Имя функции, которую сейчас выполняем.
    pub fn called_name(&self) -> &'static str { &TABLE.get().unwrap()[self.called as usize].0 }
    pub fn die(&self, why: &str) -> ! { eprintln!("нативный код: {why}\n{}", where_am_i(self)); crate::vm::exit(134) }
    /// Вызвать функцию приложения. Больше восьми целых — остальные в стек.
    pub fn call(&mut self, f: u64, a: &[u64], fl: &[u64], stack: &[u64]) -> (u64, u64) {
        let keep = self.cpu.clone(); let b = BOOT.get().unwrap();
        let n = a.len().min(8); self.cpu.x[..n].copy_from_slice(&a[..n]); for (k, v) in fl.iter().enumerate() { self.cpu.v[k] = *v as u128; }
        let rest: Vec<u64> = a[n..].iter().chain(stack).copied().collect();
        self.cpu.x[31] = (self.cpu.x[31] - rest.len() as u64 * 8) & !15; for (k, v) in rest.iter().enumerate() { unsafe { *((self.cpu.x[31] + k as u64 * 8) as *mut u64) = *v } }
        self.cpu.x[30] = b.ret; self.cpu.x[29] = 0; self.cpu.pc = f;
        let prev = ME.replace(self); let s = self.run(); ME.set(prev);
        if s != Stop::Return { self.die(&format!("вызов не вернулся: {s:?}")) }
        let r = (self.cpu.x[0], self.cpu.v[0] as u64); let (fpcr, fpsr) = (self.cpu.fpcr, self.cpu.fpsr); self.cpu = keep; self.cpu.fpcr = fpcr; self.cpu.fpsr = fpsr; r
    }
}

/// Где остановились: адрес, библиотека, цепочка вызовов.
pub fn where_am_i(g: &Guest) -> String {
    let maps = mem::maps(); let place = |a: u64| { for l in maps.lines() { let (r, rest) = l.split_once(' ').unwrap(); let (s, e) = r.split_once('-').unwrap(); let (s, e) = (u64::from_str_radix(s, 16).unwrap(), u64::from_str_radix(e, 16).unwrap()); if a >= s && a < e { let o = u64::from_str_radix(rest.split_whitespace().nth(1).unwrap_or("0"), 16).unwrap_or(0); return format!("{}+{:x}", l.rsplit(' ').next().unwrap().rsplit('/').next().unwrap(), a - s + o) } } format!("{a:x}") };
    let mut s = format!("  [{} {}] pc {}\n  lr {}\n", g.tid, g.name, place(g.cpu.pc), place(g.cpu.x[30])); let mut fp = g.cpu.x[29];
    for _ in 0..24 { if fp & 7 != 0 || !mem::readable(fp) { break } let (n, l) = unsafe { (*(fp as *const u64), *((fp + 8) as *const u64)) }; s += &format!("     {}\n", place(l)); if n <= fp { break } fp = n; }
    for k in 0..31 { s += &format!("  x{k}={:x}", g.cpu.x[k]); } s + "\n"
}

static NEXT_TID: AtomicU32 = AtomicU32::new(1);
fn next_tid() -> u32 { std::process::id() + NEXT_TID.fetch_add(1, SeqCst) }

/// clone(): поток приложения = наш поток.
pub(super) fn spawn(g: &mut Guest, a: [u64; 6]) -> E<u64> {
    if a[0] & 0x100 == 0 { return Err(posix::ENOSYS) } // отдельных процессов нет
    let tid = next_tid(); let mut c = Box::new(Guest { cpu: g.cpu.clone(), tid, mask: g.mask, name: g.name.clone(), ..Default::default() });
    c.cpu.x[0] = 0; c.cpu.x[31] = a[1]; if a[0] & 0x80000 != 0 { c.cpu.tpidr = a[3]; }
    unsafe { if a[0] & 0x100000 != 0 { *(a[2] as *mut u32) = tid; } if a[0] & 0x1000000 != 0 { *(a[4] as *mut u32) = tid; } } if a[0] & 0x200000 != 0 { c.clear_tid = a[4]; }
    if g.keep { g.child = Some(c); return Ok(tid as u64) }
    std::thread::Builder::new().stack_size(crate::thread::NATIVE_STACK).spawn(move || { let mut c = c; ME.set(&mut *c); jni::register(&c); while c.run() != Stop::Exit {} jni::detach(); jni::forget(&c); end(&c); ME.set(std::ptr::null_mut()); }).map_err(|_| posix::EAGAIN)?;
    Ok(tid as u64)
}
fn end(g: &Guest) { signal::forget(g.tid); if g.clear_tid != 0 { unsafe { (*(g.clear_tid as *const AtomicU32)).store(0, SeqCst) } sys::wake(g.clear_tid, !0, !0); } }

/// Сделать текущий поток потоком нативного кода (со своим стеком и TLS bionic).
pub fn adopt() -> &'static mut Guest {
    if let Some(g) = current() { return g }
    let mut f = FACTORY.lock().unwrap(); let f = f.as_mut().expect("нативный код не запущен"); let b = BOOT.get().unwrap();
    f.keep = true; let slot = f.call(import("malloc"), &[8], &[], &[]).0; let r = f.call(import("pthread_create"), &[slot, 0, b.park, 0], &[], &[]).0; f.call(import("free"), &[slot], &[], &[]); f.keep = false;
    assert_eq!(r, 0, "pthread_create"); let mut g = f.child.take().unwrap();
    ME.set(&mut *g); assert_eq!(g.run(), Stop::Park); let g = Box::leak(g); g.java = true; jni::register(g); ME.set(g); g
}
/// Поток заканчивается: отдать стек и TLS.
pub fn leave() { if let Some(g) = current() { let mut g = unsafe { Box::from_raw(g as *mut Guest) }; while g.run() != Stop::Exit {} jni::forget(&g); end(&g); ME.set(std::ptr::null_mut()); } }

pub fn dlopen(path: &str) -> Result<u64, String> {
    let g = adopt(); let p = std::ffi::CString::new(path).unwrap(); let h = g.call(import("dlopen"), &[p.as_ptr() as u64, 2], &[], &[]).0;
    if h == 0 { let e = g.call(import("dlerror"), &[], &[], &[]).0; return Err(unsafe { sys::cstr(e) }) } Ok(h)
}
/// Адрес функции нашей системной библиотеки (для `eglGetProcAddress`).
pub fn system_symbol(lib: &str, n: &str) -> u64 { static H: Mutex<Vec<(String, u64)>> = Mutex::new(vec![]); let have = H.lock().unwrap().iter().find(|x| x.0 == lib).map(|x| x.1); let h = have.unwrap_or_else(|| { let h = dlopen(lib).unwrap_or(0); H.lock().unwrap().push((lib.into(), h)); h }); if h == 0 { 0 } else { dlsym(h, n) } }
pub fn dlsym(h: u64, n: &str) -> u64 { let p = std::ffi::CString::new(n).unwrap(); let g = adopt(); let r = g.call(import("dlsym"), &[h, p.as_ptr() as u64], &[], &[]).0; if r == 0 { g.call(import("dlerror"), &[], &[], &[]); } r }

/// Загрузить программу в память, как ядро. Возвращает адрес начала.
fn load(b: &[u8]) -> E<u64> {
    let r = |a: usize, n: usize| b[a..a + n].iter().rev().fold(0u64, |v, x| v << 8 | *x as u64);
    let (ph, n) = (r(32, 8) as usize, r(56, 2) as usize); let seg: Vec<[u64; 5]> = (0..n).map(|k| ph + k * 56).filter(|p| r(*p, 4) == 1).map(|p| [r(p + 4, 4), r(p + 8, 8), r(p + 16, 8), r(p + 32, 8), r(p + 40, 8)]).collect();
    let end = seg.iter().map(|s| s[2] + s[4]).max().unwrap(); let base = mem::map(0, end, 0, 0x22, -1, 0)?;
    for [fl, off, va, fs, ms] in seg {
        let (s, e) = (va & !4095, (va + ms).next_multiple_of(4096)); let prot = (fl & 4) >> 2 | fl & 2 | (fl & 1) << 2;
        mem::map(base + s, e - s, 3, 0x32, -1, 0)?; unsafe { std::ptr::copy_nonoverlapping(b[off as usize..].as_ptr(), (base + va) as *mut u8, fs as usize) }; mem::protect(base + s, e - s, prot as i32)?;
    }
    Ok(base)
}

/// Загрузчик и библиотека C самого Android (AOSP, `prebuilts/runtime`, ветка android12-release; BSD и Apache 2 — `support/arm64/NOTICE.html.gz`).
const BIONIC: [(&str, &[u8]); 4] = [("linker64", include_bytes!("../../support/arm64/linker64")), ("libc.so", include_bytes!("../../support/arm64/libc.so")), ("libm.so", include_bytes!("../../support/arm64/libm.so")), ("libdl.so", include_bytes!("../../support/arm64/libdl.so"))];
/// malloc в bionic помечает свои указатели в старшем байте (`orr x, x, #1 << 56` и `#1 << 57`): ARM при обращении к памяти его
/// не смотрит, а x86 на таком адресе падает. Метка нужна ему только для порядка, поэтому вместо неё — простое копирование.
/// Rosetta на маке выполняет x86 на ARM и такие адреса прощает: проверять это можно только на настоящем x86.
fn untagged(b: &[u8]) -> Vec<u8> {
    let mut v = b.to_vec(); let mut n = 0;
    for w in v.chunks_exact_mut(4) { let i = u32::from_le_bytes(w.try_into().unwrap()); if matches!(i & 0xffff_fc00, 0xb247_0000 | 0xb248_0000) { w.copy_from_slice(&(0xaa00_03e0 | (i >> 5 & 31) << 16 | i & 31).to_le_bytes()); n += 1 } }
    debug_assert_eq!(n, 24); v
}
/// Запустить linker64 и bionic. `libs` — свои системные библиотеки; `props` — свойства системы.
pub fn start(libs: Vec<(String, Vec<u8>)>, props: &[(String, String)], env: &[(String, String)]) -> Result<(), String> {
    #[cfg(windows)] catch_crashes();
    let linker = BIONIC[0].1;
    for (n, b) in &BIONIC[1..] { posix::memory(&format!("/system/lib64/{n}"), if *n == "libc.so" { untagged(b) } else { b.to_vec() }); }
    for (n, b) in libs { posix::memory(&format!("/system/lib64/{n}"), b); }
    posix::memory("/dev/__properties__", elf::properties(props));
    let exe = elf::program(&["libc.so", "libdl.so"], &IMPORTS); for p in ["/system/bin/app_process64", "/proc/self/exe"] { posix::memory(p, exe.bytes.clone()); }
    let _ = TABLE.set(std::mem::take(&mut *HOSTS.lock().unwrap()));
    let go = || -> E<Box<Guest>> {
        let (eb, lb) = (load(&exe.bytes)?, load(linker)?); let entry = u64::from_le_bytes(linker[24..32].try_into().unwrap());
        let size = 1 << 20; let stack = mem::map(0, size, 3, 0x22, -1, 0)?; mem::name(stack, size, "[stack]"); let mut sp = stack + size - 16;
        let mut text = |s: &[u8]| { sp -= s.len() as u64 + 1; unsafe { std::ptr::copy_nonoverlapping(s.as_ptr(), sp as *mut u8, s.len()); *((sp + s.len() as u64) as *mut u8) = 0; } sp };
        let argv0 = text(b"app_process64"); let envp: Vec<u64> = env.iter().map(|(k, v)| text(format!("{k}={v}").as_bytes())).collect(); let mut rnd = [0; 16]; posix::random(&mut rnd); let rnd = text(&rnd); let (plat, fname) = (text(b"aarch64"), text(b"/system/bin/app_process64"));
        let uid = crate::vm::config().uid as u64;
        let mut v = vec![1, argv0, 0]; v.extend(envp); v.push(0);
        // HWCAP: fp, asimd, aes, pmull, sha1, sha2, crc32, atomics
        for (k, x) in [(3, eb + exe.phdr), (4, 56), (5, exe.phnum), (6, 4096), (7, lb), (8, 0), (9, eb + exe.entry), (11, uid), (12, uid), (13, uid), (14, uid), (15, plat), (16, 0x1fb), (17, 100), (23, 0), (25, rnd), (26, 0), (31, fname), (0, 0)] { v.extend([k, x]); }
        let sp = (sp - v.len() as u64 * 8) & !15; for (k, x) in v.iter().enumerate() { unsafe { *((sp + k as u64 * 8) as *mut u64) = *x } }
        let mut g = Box::new(Guest { tid: std::process::id(), name: "main".into(), ..Default::default() }); g.cpu.x[31] = sp; g.cpu.pc = lb + entry;
        ME.set(&mut *g); let s = g.run(); ME.set(std::ptr::null_mut()); if s != Stop::Park { return Err(posix::EINVAL) }
        let _ = BOOT.set(Boot { park: eb + exe.park, ret: eb + exe.ret, got: (0..IMPORTS.len() as u64).map(|k| unsafe { *((eb + exe.got + k * 8) as *const u64) }).collect() });
        Ok(g)
    };
    let g = go().map_err(|e| format!("linker64 не запустился: {}", posix::error_name(e)))?;
    *FACTORY.lock().unwrap() = Some(g); Ok(())
}
unsafe impl Send for Guest {}
