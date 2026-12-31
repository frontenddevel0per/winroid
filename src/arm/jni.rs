//! JNI: Java зовёт нативный код, нативный код зовёт Java.
//!
//! Пока работает код ARM64, поток для сборщика — «не трогает кучу»; любая функция JNI возвращает его на время вызова.
//! Объекты приложению не показываем: `jobject` — номер в списке потока (…1), глобальный (…2) или слабый (…3).
use super::{adopt, current, mem, Guest};
use crate::{class::{self, *}, gc, heap::{self, Ref}, interp, jmethod, joff, natives, thread::*};
use std::sync::{Mutex, OnceLock};

#[derive(Default)]
pub struct Jni { locals: Vec<Ref>, frames: Vec<usize>, loader: u32 }
/// Списки всех потоков — для сборщика.
static ALL: Mutex<Vec<usize>> = Mutex::new(vec![]);
pub fn each_local(mut f: impl FnMut(Ref)) { for p in ALL.lock().unwrap().iter() { for &r in unsafe { &(*(*p as *const Guest)).jni.locals } { f(r); } } }
pub fn register(g: &Guest) { ALL.lock().unwrap().push(g as *const _ as usize); }
pub fn forget(g: &Guest) { ALL.lock().unwrap().retain(|p| *p != g as *const _ as usize); }

impl Guest {
    fn local(&mut self, r: Ref) -> u64 { if r == 0 { return 0 } self.jni.locals.push(r); (self.jni.locals.len() as u64) << 4 | 1 }
    fn get(&self, j: u64) -> Ref {
        let i = (j >> 4) as usize;
        match j & 15 { _ if j == 0 => 0, 1 => self.jni.locals.get(i - 1).copied().unwrap_or(0), 2 => gc::global_get(i as u32), 3 => gc::WEAK.lock().unwrap().get(i).copied().unwrap_or(0), _ => self.die(&format!("негодная ссылка JNI {j:x}")) }
    }
    fn class(&self, j: u64) -> &'static Class { let r = self.get(j); if r == 0 { self.die("JNI: класс null") } class::of_mirror(r) }
}

pub fn mutf8(s: &[u16]) -> Vec<u8> {
    let mut b = Vec::with_capacity(s.len());
    for &c in s { if c != 0 && c < 0x80 { b.push(c as u8) } else if c < 0x800 { b.extend([0xc0 | (c >> 6) as u8, 0x80 | c as u8 & 63]) } else { b.extend([0xe0 | (c >> 12) as u8, 0x80 | (c >> 6) as u8 & 63, 0x80 | c as u8 & 63]) } }
    b
}
pub fn from_mutf8(b: &[u8]) -> Vec<u16> {
    if b.is_ascii() { return b.iter().map(|&c| c as u16).collect() }
    let (mut v, mut i) = (vec![], 0); let c = |k: usize| b.get(k).copied().unwrap_or(0) as u32 & 63;
    while i < b.len() {
        let a = b[i] as u32;
        if a < 0x80 { v.push(a as u16); i += 1 } else if a < 0xe0 { v.push(((a & 31) << 6 | c(i + 1)) as u16); i += 2 } else if a < 0xf0 { v.push(((a & 15) << 12 | c(i + 1) << 6 | c(i + 2)) as u16); i += 3 }
        else { let x = ((a & 7) << 18 | c(i + 1) << 12 | c(i + 2) << 6 | c(i + 3)).wrapping_sub(0x10000); v.push(0xd800 | (x >> 10) as u16 & 0x3ff); v.push(0xdc00 | x as u16 & 0x3ff); i += 4 }
    }
    v
}
unsafe fn cbytes(p: u64) -> &'static [u8] { if p == 0 { b"" } else { unsafe { std::ffi::CStr::from_ptr(p as _) }.to_bytes() } }

// ---- переменные аргументы ----
/// Аргументы вызова с многоточием, `va_list` или `jvalue[]`.
pub enum Va { Regs { g: usize, f: usize, sp: u64, x: [u64; 8], v: [u64; 8] }, List(u64), Array(u64) }
impl Va {
    pub fn dots(g: &Guest, fixed: usize) -> Va { Va::Regs { g: fixed, f: 0, sp: g.cpu.x[31], x: g.cpu.x[..8].try_into().unwrap(), v: std::array::from_fn(|k| g.cpu.v[k] as u64) } }
    pub fn int(&mut self) -> u64 { unsafe { match self {
        Va::Regs { g, sp, x, .. } => if *g < 8 { *g += 1; x[*g - 1] } else { *sp += 8; *((*sp - 8) as *const u64) },
        Va::List(l) => { let o = *((*l + 24) as *const i32); if o < 0 { *((*l + 24) as *mut i32) = o + 8; *((*((*l + 8) as *const u64)).wrapping_add(o as i64 as u64) as *const u64) } else { let s = *(*l as *const u64); *(*l as *mut u64) = s + 8; *(s as *const u64) } }
        Va::Array(a) => { *a += 8; *((*a - 8) as *const u64) }
    } } }
    pub fn fp(&mut self) -> f64 { unsafe { f64::from_bits(match self {
        Va::Regs { f, sp, v, .. } => if *f < 8 { *f += 1; v[*f - 1] } else { *sp += 8; *((*sp - 8) as *const u64) },
        Va::List(l) => { let o = *((*l + 28) as *const i32); if o < 0 { *((*l + 28) as *mut i32) = o + 16; *((*((*l + 16) as *const u64)).wrapping_add(o as i64 as u64) as *const u64) } else { let s = *(*l as *const u64); *(*l as *mut u64) = s + 8; *(s as *const u64) } }
        Va::Array(_) => return self.int_as_f(),
    }) } }
    fn int_as_f(&mut self) -> f64 { f64::from_bits(self.int()) }
    fn float(&mut self) -> f32 { if let Va::Array(_) = self { f32::from_bits(self.int() as u32) } else { self.fp() as f32 } }
}

// ---- Java → нативный код ----
const TAG: u64 = 1 << 63;
pub fn is_guest(p: *mut ()) -> bool { p as u64 & TAG != 0 }
static LIBS: Mutex<Vec<(String, u64)>> = Mutex::new(vec![]);

fn mangle(s: &[u8]) -> String {
    let mut o = String::new();
    for c in String::from_utf8_lossy(s).encode_utf16() { match c { 47 => o.push('_'), 95 => o += "_1", 59 => o += "_2", 91 => o += "_3", c if c < 128 && (c as u8).is_ascii_alphanumeric() => o.push(c as u8 as char), c => o += &format!("_0{c:04x}") } }
    o
}
/// Найти функцию по имени `Java_пакет_Класс_метод` в загруженных библиотеках.
pub fn find(t: &mut Thread, m: &'static Method) -> bool {
    let libs = LIBS.lock().unwrap().clone(); if libs.is_empty() { return false }
    let d = m.class().desc; let short = format!("Java_{}_{}", mangle(&d[1..d.len() - 1]), mangle(sym_name(m.name)));
    let sig = sym_name(m.sig); let long = format!("{short}__{}", mangle(&sig[1..sig.iter().position(|c| *c == b')').unwrap()]));
    let f = t.safe(|| libs.iter().find_map(|l| [&short, &long].into_iter().map(|n| super::dlsym(l.1, n)).find(|a| *a != 0)));
    match f { Some(f) => { m.native.store((f | TAG) as *mut (), std::sync::atomic::Ordering::Release); true } None => false }
}
pub fn invoke(t: &mut Thread, m: &'static Method, args: *const u32, f: *mut ()) -> R<u64> {
    let g = match current() { Some(g) => g, None => t.safe(adopt) }; let f = f as u64 & !TAG;
    let base = g.jni.locals.len(); let keep = std::mem::replace(&mut g.jni.loader, gc::global(m.class().loader()));
    let (mut x, mut v, mut st) = (vec![env()], vec![], vec![]); let w = |i: usize| unsafe { *args.add(i) }; let mut i = 0;
    let me = if m.is_static() { m.class().mirror() } else { i = 1; w(0) }; x.push(g.local(me));
    for &k in &m.shorty[1..] {
        let a = match k { b'J' | b'D' => { i += 2; w(i - 2) as u64 | (w(i - 1) as u64) << 32 } b'L' | b'[' => { i += 1; g.local(w(i - 1)) } b'F' => { i += 1; w(i - 1) as u64 } _ => { i += 1; w(i - 1) as i32 as i64 as u64 } };
        if matches!(k, b'F' | b'D') { if v.len() < 8 { v.push(a) } else { st.push(a) } } else if x.len() < 8 { x.push(a) } else { st.push(a) }
    }
    if super::trace() { eprintln!("[{}] JNI {}", g.tid, m.full()); }
    let r = t.safe(|| g.call(f, &x, &v, &st));
    let r = match m.shorty[0] { b'L' | b'[' => g.get(r.0) as u64, b'F' => r.1 as u32 as u64, b'D' => r.1, b'Z' => r.0 as u8 as u64 & 1, b'B' => r.0 as i8 as i32 as u32 as u64, b'S' => r.0 as i16 as i32 as u32 as u64, b'C' => r.0 as u16 as u64, b'I' => r.0 as u32 as u64, b'J' => r.0, _ => 0 };
    g.jni.locals.truncate(base); gc::global_free(std::mem::replace(&mut g.jni.loader, keep));
    if t.exception != 0 { Err(Exc) } else { Ok(r) }
}

/// System.loadLibrary: загрузить и позвать JNI_OnLoad.
pub fn load(t: &mut Thread, path: &str, loader: Ref) -> Result<(), String> {
    if LIBS.lock().unwrap().iter().any(|l| l.0 == path) { return Ok(()) }
    let (h, on) = t.safe(|| -> Result<_, String> { let h = super::dlopen(path)?; Ok((h, super::dlsym(h, "JNI_OnLoad"))) })?;
    LIBS.lock().unwrap().push((path.into(), h));
    if on == 0 { return Ok(()) }
    let g = current().unwrap(); let base = g.jni.locals.len(); let keep = std::mem::replace(&mut g.jni.loader, gc::global(loader));
    let v = t.safe(|| g.call(on, &[vm(), 0], &[], &[]).0) as u32;
    g.jni.locals.truncate(base); gc::global_free(std::mem::replace(&mut g.jni.loader, keep));
    if t.exception != 0 { return Ok(()) }
    if !matches!(v, 0x10001 | 0x10002 | 0x10004 | 0x10006 | 0x10008) { return Err(format!("JNI_ERR returned from JNI_OnLoad in \"{path}\"")) }
    Ok(())
}

// ---- таблицы ----
pub const FIRST: u32 = 0x1000;
const ENV: usize = 233;
/// Память приложения: [указатель на таблицу][таблица][переходы] для JNIEnv и JavaVM.
fn tables() -> &'static (u64, u64) {
    static T: OnceLock<(u64, u64)> = OnceLock::new();
    T.get_or_init(|| {
        let code = mem::map(0, 4096, 3, 0x22, -1, 0).unwrap(); let data = mem::map(0, 4096, 3, 0x22, -1, 0).unwrap(); let n = ENV + 8; let put = |a: u64, v: u64| unsafe { *(a as *mut u64) = v };
        for k in 0..n as u64 { put(code + k * 8, (0xd4000001 | (FIRST as u64 + k) << 5) | 0xd65f03c0 << 32); put(data + 16 + k * 8, code + k * 8); }
        put(data, data + 16); put(data + 8, data + 16 + ENV as u64 * 8); let _ = mem::protect(code, 4096, 5);
        (data, data + 8)
    })
}
pub fn env() -> u64 { tables().0 }
pub fn vm() -> u64 { tables().1 }

// ---- нативный код → Java ----
fn select_args(t: &mut Thread, g: &mut Guest, m: &'static Method, this: Option<Ref>, va: &mut Va) -> Vec<u32> {
    let _ = t; let mut v: Vec<u32> = this.into_iter().collect();
    for &k in &m.shorty[1..] { match k { b'L' | b'[' => { let j = va.int(); v.push(g.get(j)) } b'J' => v.extend(natives::two(va.int() as i64)), b'D' => v.extend(natives::two(va.fp().to_bits() as i64)), b'F' => v.push(va.float().to_bits()), b'Z' => v.push(va.int() as u8 as u32), b'B' => v.push(va.int() as i8 as i32 as u32), b'S' => v.push(va.int() as i16 as i32 as u32), b'C' => v.push(va.int() as u16 as u32), _ => v.push(va.int() as u32) } }
    v
}
/// how: 0 — виртуально, 1 — именно этот метод, 2 — статически
fn call_java(t: &mut Thread, g: &mut Guest, how: u32, form: u32) {
    let x = g.cpu.x; let mid = if how == 1 { x[3] } else { x[2] }; let m = unsafe { &*(mid as *const Method) }; let fixed = if how == 1 { 4 } else { 3 };
    if mid == 0 { g.die("JNI: метод null") }
    let mut va = match form { 0 => Va::dots(g, fixed), 1 => Va::List(x[fixed]), _ => Va::Array(x[fixed]) };
    let this = if m.is_static() { None } else { Some(g.get(x[1])) }; let a = select_args(t, g, m, this, &mut va);
    if this == Some(0) { g.die(&format!("JNI: {} у null", m.full())) }
    let r = if m.is_static() { interp::init_class(t, m.class()).and_then(|_| t.call(m, &a)) } else if how == 0 { t.call_virtual(m, &a) } else { t.call(m, &a) };
    ret(g, m.shorty[0], r.unwrap_or(0));
}
fn ret(g: &mut Guest, k: u8, r: u64) { match k { b'L' | b'[' => { let j = g.local(r as u32); g.cpu.x[0] = j } b'F' | b'D' => g.cpu.v[0] = r as u128, b'V' => {} b'J' => g.cpu.x[0] = r, _ => g.cpu.x[0] = r as i32 as i64 as u64 } }
const KINDS: [u8; 9] = [b'L', b'Z', b'B', b'C', b'S', b'I', b'J', b'F', b'D'];

fn thread_object(t: &mut Thread, name: &str, group: Ref, daemon: bool) -> R<()> {
    let k = known().thread; let o = t.new_object(k)?; t.object = o; t.shared.object.store(o, std::sync::atomic::Ordering::Relaxed);
    let g = class::find_class(t, 0, b"Ljava/lang/ThreadGroup;")?; let group = if group != 0 { group } else { heap::get(g.mirror(), g.field("mainThreadGroup", "Ljava/lang/ThreadGroup;").off()) };
    heap::put(o, k.field("priority", "I").off(), 5); heap::put(o, k.field("group", "Ljava/lang/ThreadGroup;").off(), group);
    let n = if name.is_empty() { 0 } else { t.string(name)? };
    t.call(k.method("<init>", "(Ljava/lang/ThreadGroup;Ljava/lang/String;IZ)V"), &[o, group, n, 5, daemon as u32])?;
    heap::put(o, k.field("nativePeer", "J").off(), t.shared as *const _ as u64); Ok(())
}
/// Поток, начатый нативным кодом, больше не поток Java.
pub fn detach() { if !attached() { return } let t = crate::thread::current(); t.back(|t| { let _ = natives::lang::finish_thread(t); }); t.leave_safe(); t.detach(); }

pub fn call(g: &mut Guest, n: u32) {
    if n >= ENV as u32 { return vm_call(g, n - ENV as u32) }
    if !attached() { g.die(&format!("JNI {n} из потока без AttachCurrentThread")) }
    let t = crate::thread::current();
    if super::trace() { eprintln!("[{}] JNIEnv #{n} ({:x}, {:x}, {:x})", g.tid, g.cpu.x[1], g.cpu.x[2], g.cpu.x[3]); }
    t.back(|t| { if env_call(t, g, n).is_err() && !matches!(n, 6 | 33 | 94 | 113 | 144) { g.cpu.x[0] = 0; } });
}
fn elem_kind(n: u32) -> u8 { KINDS[1 + n as usize] }
fn env_call(t: &mut Thread, g: &mut Guest, n: u32) -> R<()> {
    let x = g.cpu.x; let mut out: Option<u64> = None;
    match n {
        4 => out = Some(0x10006),
        6 => {
            g.cpu.x[0] = 0; let nm = String::from_utf8_lossy(unsafe { cbytes(x[1]) }).into_owned(); let d = if nm.starts_with('[') { nm.clone() } else { format!("L{nm};") };
            let l = gc::global_get(g.jni.loader); let l = if g.jni.loader == 0 { let m = jmethod!(t, "Ljava/lang/ClassLoader;", "getSystemClassLoader", "()Ljava/lang/ClassLoader;"); t.call(m, &[])? as Ref } else { l };
            if super::trace() { eprintln!("  FindClass {nm}"); }
            let c = class::find_class(t, natives::lang::real_loader(l), d.as_bytes())?; interp::init_class(t, c)?; out = Some(g.local(c.mirror()));
        }
        7 => { let o = g.get(x[1]); out = Some(natives::reflect::method_of(t, o)? as *const _ as u64) } 8 => { let o = g.get(x[1]); out = Some(natives::reflect::field_of(t, o)? as *const _ as u64) }
        9 => { let o = natives::reflect::new_method(t, unsafe { &*(x[2] as *const Method) })?; out = Some(g.local(o)) } 12 => { let o = natives::reflect::new_field(t, unsafe { &*(x[2] as *const Field) })?; out = Some(g.local(o)) }
        10 => { let c = g.class(x[1]); out = Some(match c.sup { Some(s) if !c.is_interface() => g.local(s.mirror()), _ => 0 }) }
        11 => out = Some(g.class(x[1]).assignable(g.class(x[2])) as u64),
        13 => { t.exception = g.get(x[1]); out = Some(0) }
        14 => { let c = g.class(x[1]); let s = from_mutf8(unsafe { cbytes(x[2]) }); out = Some(0); interp::init_class(t, c)?; let o = t.new_object(c)?; if x[2] == 0 { t.call(c.method("<init>", "()V"), &[o])?; } else { let s = t.string16(&s)?; t.call(c.method("<init>", "(Ljava/lang/String;)V"), &[o, s])?; } t.exception = o; }
        15 => out = Some(g.local(t.exception)), 16 => { let e = t.exception; if e != 0 { eprintln!("{}", natives::lang::stack_text(t, e)); t.exception = e; } } 17 => t.exception = 0, 228 => out = Some((t.exception != 0) as u64),
        18 => g.die(&format!("FatalError: {}", String::from_utf8_lossy(unsafe { cbytes(x[1]) }))),
        19 => { let l = g.jni.locals.len(); g.jni.frames.push(l); out = Some(0) } 20 => { let r = g.get(x[1]); if let Some(l) = g.jni.frames.pop() { g.jni.locals.truncate(l); } out = Some(g.local(r)) }
        21 => { let r = g.get(x[1]); out = Some(if r == 0 { 0 } else { (gc::global(r) as u64) << 4 | 2 }) } 22 => { if x[1] & 15 == 2 { gc::global_free((x[1] >> 4) as u32) } }
        23 => { if x[1] & 15 == 1 { let i = (x[1] >> 4) as usize - 1; let base = g.jni.frames.last().copied().unwrap_or(0); if i < g.jni.locals.len() { g.jni.locals[i] = 0; while g.jni.locals.len() > base && g.jni.locals.last() == Some(&0) { g.jni.locals.pop(); } } } }
        24 => out = Some((g.get(x[1]) == g.get(x[2])) as u64), 25 => { let r = g.get(x[1]); out = Some(g.local(r)) } 26 => out = Some(0),
        27 => { let c = g.class(x[1]); interp::init_class(t, c)?; let o = t.new_object(c)?; out = Some(g.local(o)) }
        28..=30 => {
            let (c, m) = (g.class(x[1]), unsafe { &*(x[2] as *const Method) }); interp::init_class(t, c)?;
            let mut va = match n { 28 => Va::dots(g, 3), 29 => Va::List(x[3]), _ => Va::Array(x[3]) };
            let o = if c.desc == b"Ljava/lang/String;" { let f = interp::string_ctor(t, m)?; let a = select_args(t, g, m, None, &mut va); t.call(f, &a)? as Ref } else { let o = t.new_object(c)?; let a = select_args(t, g, m, Some(o), &mut va); t.call(m, &a)?; o };
            out = Some(g.local(o));
        }
        31 => { let r = g.get(x[1]); out = Some(g.local(class_of(r).mirror())) } 32 => { let r = g.get(x[1]); out = Some((r == 0 || class_of(r).assignable(g.class(x[2]))) as u64) }
        33 | 113 | 94 | 144 => {
            g.cpu.x[0] = 0; let (c, a, b) = (g.class(x[1]), unsafe { cbytes(x[2]) }, unsafe { cbytes(x[3]) }); if c.prim == 0 && !c.is_array() { interp::init_class(t, c)?; }
            if super::trace() { eprintln!("  {} {} {}", c.name(), String::from_utf8_lossy(a), String::from_utf8_lossy(b)); }
            if n == 33 || n == 113 {
                let (s, g_) = (sym(a), sym(b)); let m = c.find_method(s, g_).or_else(|| c.default_method(s, g_)).or_else(|| c.iftable.iter().find_map(|i| i.own_method(s, g_))).filter(|m| m.is_static() == (n == 113));
                match m { Some(m) => out = Some(m as *const Method as u64), None => return Err(t.throw("Ljava/lang/NoSuchMethodError;", &format!("no {} method \"{}.{}{}\"", if n == 33 { "non-static" } else { "static" }, c.name(), String::from_utf8_lossy(a), String::from_utf8_lossy(b)))) }
            } else { match c.find_field(sym(a), b).filter(|f| f.is_static() == (n == 144)) { Some(f) => out = Some(f as *const Field as u64), None => return Err(t.throw("Ljava/lang/NoSuchFieldError;", &format!("no \"{}\" field \"{}\" in class \"{}\"", String::from_utf8_lossy(b), String::from_utf8_lossy(a), c.name()))) } }
        }
        34..=63 => call_java(t, g, 0, (n - 34) % 3), 64..=93 => call_java(t, g, 1, (n - 64) % 3), 114..=143 => call_java(t, g, 2, (n - 114) % 3),
        95..=103 | 145..=153 => { let f = unsafe { &*(x[2] as *const Field) }; let o = if n >= 145 { f.class().mirror() } else { g.get(x[1]) }; if o == 0 { g.die("JNI: поле у null") } let v = if f.volatile() { std::sync::atomic::fence(std::sync::atomic::Ordering::SeqCst); interp::get_raw(o, f.off(), f.desc[0]) } else { interp::get_raw(o, f.off(), f.desc[0]) }; ret(g, f.desc[0], v) }
        104..=112 | 154..=162 => { let f = unsafe { &*(x[2] as *const Field) }; let o = if n >= 154 { f.class().mirror() } else { g.get(x[1]) }; if o == 0 { g.die("JNI: поле у null") } let v = match f.desc[0] { b'L' | b'[' => g.get(x[3]) as u64, b'F' | b'D' => g.cpu.v[0] as u64, _ => x[3] }; interp::put_raw(o, f.off(), f.desc[0], v); if f.volatile() { std::sync::atomic::fence(std::sync::atomic::Ordering::SeqCst); } }
        163 => { let s = unsafe { std::slice::from_raw_parts(if x[2] == 0 { 2 } else { x[1] } as *const u16, x[2] as usize) }; let r = t.string16(s)?; out = Some(g.local(r)) }
        164 => out = Some(str_len(g.get(x[1])) as u64),
        165 | 224 => { let mut s = chars(g.get(x[1])); s.push(0); if x[2] != 0 { unsafe { *(x[2] as *mut u8) = 1 } } out = Some(keep(s)) } 166 | 225 | 170 => release(x[2]),
        167 => { if x[1] == 0 { out = Some(0) } else { let s = from_mutf8(unsafe { cbytes(x[1]) }); let r = t.string16(&s)?; out = Some(g.local(r)) } }
        168 => out = Some(mutf8(&chars(g.get(x[1]))).len() as u64), 169 => { let r = g.get(x[1]); if r == 0 { g.die("GetStringUTFChars(null)") } let mut s = mutf8(&chars(r)); s.push(0); if x[2] != 0 { unsafe { *(x[2] as *mut u8) = 1 } } out = Some(keep(s)) }
        171 => out = Some(array_len(g.get(x[1])) as u64),
        172 => { let c = g.class(x[2]); let a = class::array_of(t, c)?; let r = t.new_array(a, x[1] as i32)?; let v = g.get(x[3]); if v != 0 { array_mut::<Ref>(r).fill(v) } out = Some(g.local(r)) }
        173 => { let a = array::<Ref>(g.get(x[1])); match a.get(x[2] as u32 as usize) { Some(&r) => out = Some(g.local(r)), None => return Err(t.throw("Ljava/lang/ArrayIndexOutOfBoundsException;", &format!("length={}; index={}", a.len(), x[2] as i32))) } }
        174 => { let v = g.get(x[3]); let a = array_mut::<Ref>(g.get(x[1])); let n = a.len(); match a.get_mut(x[2] as u32 as usize) { Some(r) => *r = v, None => return Err(t.throw("Ljava/lang/ArrayIndexOutOfBoundsException;", &format!("length={n}; index={}", x[2] as i32))) } }
        175..=182 => { let r = t.array_of(std::str::from_utf8(&[elem_kind(n - 175)]).unwrap(), 0).and_then(|e| t.new_array(class_of(e), x[1] as i32))?; out = Some(g.local(r)) }
        // массивы не двигаются: отдаём их память как есть
        183..=190 | 222 => { let r = g.get(x[1]); if x[2] != 0 { unsafe { *(x[2] as *mut u8) = 0 } } out = Some(heap::at::<u8>(r, ARRAY_DATA) as u64) } 191..=198 | 223 => {}
        199..=214 => {
            let set = n >= 207; let k = shift_of(elem_kind(if set { n - 207 } else { n - 199 })) as usize; let r = g.get(x[1]); let (s, l) = (x[2] as i32 as i64, x[3] as i32 as i64); let len = array_len(r) as i64;
            if s < 0 || l < 0 || s + l > len { return Err(t.throw("Ljava/lang/ArrayIndexOutOfBoundsException;", &format!("offset={s} length={l} src.length={len}"))) }
            let p = heap::at::<u8>(r, ARRAY_DATA + ((s as usize) << k)); let c = (l as usize) << k; unsafe { if set { std::ptr::copy(x[4] as *const u8, p, c) } else { std::ptr::copy(p, x[4] as *mut u8, c) } }
        }
        215 => {
            let c = g.class(x[1]); out = Some(0);
            for k in 0..x[3] as u32 as u64 { let e = unsafe { *((x[2] + k * 24) as *const [u64; 3]) }; let (a, b) = unsafe { (cbytes(e[0]), cbytes(e[1])) }; let b = b.strip_prefix(b"!").unwrap_or(b);
                let m = c.own_method(sym(a), sym(b)).or_else(|| c.find_method(sym(a), sym(b)));
                match m { Some(m) if m.is_native() => m.native.store((e[2] | TAG) as *mut (), std::sync::atomic::Ordering::Release), _ => { t.throw("Ljava/lang/NoSuchMethodError;", &format!("no static or non-static method \"{}.{}{}\"", c.name(), String::from_utf8_lossy(a), String::from_utf8_lossy(b))); out = Some(-1i64 as u64); break } } }
        }
        216 => { for m in &g.class(x[1]).methods { if is_guest(m.native.load(std::sync::atomic::Ordering::Relaxed)) { m.native.store(std::ptr::null_mut(), std::sync::atomic::Ordering::Release) } } out = Some(0) }
        217 => { let r = g.get(x[1]); monitor_enter(t, r); out = Some(0) } 218 => { let r = g.get(x[1]); out = Some(0); monitor_exit(t, r)? }
        219 => { unsafe { *(x[1] as *mut u64) = vm() } out = Some(0) }
        220 | 221 => { let s = chars(g.get(x[1])); let (a, l) = (x[2] as i32 as usize, x[3] as i32 as usize); if a > s.len() || l > s.len() - a { return Err(t.throw("Ljava/lang/StringIndexOutOfBoundsException;", &format!("offset={} length={} string.length()={}", x[2] as i32, x[3] as i32, s.len()))) } unsafe { if n == 220 { std::ptr::copy_nonoverlapping(s[a..].as_ptr(), x[4] as *mut u16, l) } else { let b = mutf8(&s[a..a + l]); std::ptr::copy_nonoverlapping(b.as_ptr(), x[4] as *mut u8, b.len()); *((x[4] + b.len() as u64) as *mut u8) = 0; } } }
        226 => { let r = g.get(x[1]); if r == 0 { out = Some(0) } else { let mut w = gc::WEAK.lock().unwrap(); let i = match w.iter().skip(1).position(|r| *r == Ref::MAX) { Some(i) => { w[i + 1] = r; i + 1 } None => { if w.is_empty() { w.push(0) } w.push(r); w.len() - 1 } }; out = Some((i as u64) << 4 | 3) } }
        227 => { if x[1] & 15 == 3 { gc::WEAK.lock().unwrap()[(x[1] >> 4) as usize] = 0 } }
        229 => { let [a, b] = natives::two(x[1] as i64); let r = natives::new_with(t, "Ljava/nio/DirectByteBuffer;", "(JI)V", &[a, b, x[2] as u32])?; out = Some(g.local(r)) }
        230 => { let r = g.get(x[1]); let c = class::find_class(t, 0, b"Ljava/nio/DirectByteBuffer;")?; let mut k = class_of(r); while !k.name().contains("Direct") { match k.sup { Some(s) => k = s, None => { g.cpu.x[0] = 0; return Ok(()) } } } let _ = c; out = Some(heap::get::<u64>(r, joff!(t, "Ljava/nio/Buffer;", "address", "J"))) }
        231 => { let r = g.get(x[1]); out = Some(heap::get::<i32>(r, joff!(t, "Ljava/nio/Buffer;", "capacity", "I")) as i64 as u64) }
        232 => out = Some(if x[1] & 15 <= 3 { x[1] & 15 } else { 0 }),
        _ => g.die(&format!("нет функции JNI {n}")),
    }
    if let Some(v) = out { g.cpu.x[0] = v } Ok(())
}
/// Строки, отданные приложению: своя память до Release.
fn keep<T: Copy>(v: Vec<T>) -> u64 { let n = std::mem::size_of_val(&v[..]) + 16; unsafe { let p = std::alloc::alloc(std::alloc::Layout::from_size_align(n, 16).unwrap()); *(p as *mut usize) = n; std::ptr::copy_nonoverlapping(v.as_ptr() as *const u8, p.add(16), n - 16); p as u64 + 16 } }
fn release(p: u64) { if p != 0 { unsafe { let p = (p - 16) as *mut u8; std::alloc::dealloc(p, std::alloc::Layout::from_size_align(*(p as *const usize), 16).unwrap()) } } }

fn vm_call(g: &mut Guest, n: u32) {
    let x = g.cpu.x; let put = |v: u64| unsafe { if x[1] != 0 { *(x[1] as *mut u64) = v } };
    g.cpu.x[0] = match n {
        3 => 0,
        4 | 7 => {
            if !attached() {
                let (name, group) = if x[2] == 0 { (String::new(), 0) } else { unsafe { (super::sys::cstr(*((x[2] + 8) as *const u64)), *((x[2] + 16) as *const u64)) } };
                let t = Thread::attach(); let gr = g.get(group); let r = thread_object(t, &name, gr, n == 7); if r.is_err() { t.exception = 0; } t.enter_safe();
            }
            put(env()); 0
        }
        5 => { if g.java { return g.cpu.x[0] = -1i64 as u64 } detach(); 0 }
        6 => if attached() { put(env()); 0 } else { put(0); -2i64 as u64 },
        _ => g.die(&format!("нет функции JavaVM {n}")),
    };
}
/// Позвать `f` с объектом по его ссылке JNI (для функций вроде `AndroidBitmap_getInfo`).
/// `ByteBuffer` поверх памяти, которой владеет не Java.
pub fn direct(t: &mut Thread, p: u64, n: u64) -> R<Ref> { let [a, b] = natives::two(p as i64); natives::new_with(t, "Ljava/nio/DirectByteBuffer;", "(JI)V", &[a, b, n as u32]) }
pub fn with_ref<T>(g: &mut Guest, j: u64, f: impl FnOnce(&mut Thread, Ref) -> T) -> T { if !attached() { g.die("функция Android из потока без AttachCurrentThread") } let r = g.get(j); crate::thread::current().back(|t| f(t, r)) }
