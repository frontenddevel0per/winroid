//! Интерпретатор DEX. Он же — эталон, по которому потом проверяется JIT.
use crate::{
    class::*,
    dex::NO_INDEX,
    heap::{self, Ref},
    insn, natives,
    thread::*,
};
use std::{
    cell::Cell,
    sync::{atomic::{fence, AtomicU64, Ordering::*}, Condvar, Mutex},
};

// ---- вызов ----

/// Выполнить метод. `args` — `m.ins` слов: this и параметры.
pub fn invoke(t: &mut Thread, m: &'static Method, args: *const u32) -> R<u64> {
    if m.access & (ACC_NATIVE | ACC_ABSTRACT) != 0 || m.insns.is_null() { return invoke_native(t, m, args); }
    if watch().is_some() { watched(t, m, args); }
    t.enter()?;
    let regs = t.top;
    let (n, ins) = (m.registers as usize, m.ins as usize);
    let frame = Frame { method: m, pc: Cell::new(0), prev: t.frame, regs };
    unsafe {
        std::ptr::write_bytes(regs, 0, n - ins);
        std::ptr::copy_nonoverlapping(args, regs.add(n - ins), ins);
        t.top = regs.add(n);
    }
    t.frame = &frame;
    let lock = if m.access & ACC_SYNCHRONIZED != 0 { let o = if m.is_static() { m.class().mirror() } else { unsafe { *args } }; monitor_enter(t, o); o } else { 0 };
    let ready = if crate::jit::warm(m) { crate::jit::enter(t, m, regs, &frame, 0) } else { None };
    let r = match ready { Some(r) => r, None => unsafe { run::<false>(t, m, regs, &frame, 0) } };
    if lock != 0 {
        let e = t.exception;
        if monitor_exit(t, lock).is_err() && r.is_err() { t.exception = e; }
    }
    t.frame = frame.prev;
    t.top = regs;
    t.depth -= 1;
    r
}

/// Отладка: `WR_WATCH=начало полного имени метода` — печатать вызовы с аргументами.
#[inline(always)]
fn watch() -> Option<&'static String> { static W: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new(); W.get_or_init(|| std::env::var("WR_WATCH").ok()).as_ref() }
#[cold]
fn watched(t: &mut Thread, m: &'static Method, args: *const u32) {
    if BUSY.get() || !watch().unwrap().split('|').any(|w| m.full().starts_with(w)) { return; }
    BUSY.set(true);
    let mut s = format!("вызов {}:", m.full()); let mut i = 0; let w = |i: usize| unsafe { *args.add(i) };
    if !m.is_static() { i = 1; }
    for &k in &m.shorty[1..] {
        match k {
            b'L' | b'[' => { let o = w(i); i += 1; if o == 0 { s += " null"; } else { if class_of(o).assignable(known().throwable) { s += "\n"; s += &natives::lang::stack_text(t, o); continue; } let f = known().object.method("toString", "()Ljava/lang/String;"); match t.call_virtual(f, &[o]) { Ok(r) if r != 0 => { s += " "; s.push_str(&text(r as u32)); } _ => { t.exception = 0; s += " ?"; } } } }
            b'J' | b'D' => { s += &format!(" {}", (w(i) as u64 | (w(i + 1) as u64) << 32) as i64); i += 2; }
            _ => { s += &format!(" {}", w(i) as i32); i += 1; }
        }
    }
    eprintln!("{s}"); BUSY.set(false);
}
thread_local!(static BUSY: Cell<bool> = const { Cell::new(false) });

fn invoke_native(t: &mut Thread, m: &'static Method, args: *const u32) -> R<u64> {
    if m.is_abstract() { return Err(t.throw("Ljava/lang/AbstractMethodError;", &format!("abstract method \"{}\"", m.full()))); }
    t.enter()?;
    let frame = Frame { method: m, pc: Cell::new(0), prev: t.frame, regs: args as *mut u32 };
    t.frame = &frame;
    let lock = if m.access & ACC_SYNCHRONIZED != 0 { let o = if m.is_static() { m.class().mirror() } else { unsafe { *args } }; monitor_enter(t, o); o } else { 0 };
    let r = natives::call(t, m, args);
    if crate::prof::due(t) { crate::prof::sample(t); }
    if lock != 0 { let _ = monitor_exit(t, lock); }
    t.frame = frame.prev;
    t.depth -= 1;
    r
}

/// Какой метод выполнять для объекта класса `c`, если в коде написан `m`.
#[inline(always)]
pub fn select(t: &mut Thread, c: &'static Class, m: &'static Method) -> R<&'static Method> {
    if m.class().is_interface() { return select_interface(t, c, m); }
    if m.vindex == NO_INDEX { return Ok(m); }
    Ok(unsafe { c.vtable.get_unchecked(m.vindex as usize) })
}

fn select_interface(t: &mut Thread, c: &'static Class, m: &'static Method) -> R<&'static Method> {
    let (a, b) = (c as *const _ as usize, m as *const _ as usize);
    let slot = (a >> 5 ^ b >> 4 ^ b >> 11) & (ICACHE - 1);
    let e = t.icache[slot];
    if e[0] == a && e[1] == b { return Ok(unsafe { &*(e[2] as *const Method) }); }
    let mut found = None;
    let mut k = Some(c);
    while let Some(x) = k {
        if let Some(y) = x.own_method(m.name, m.sig) { if !y.is_static() && !y.is_abstract() { found = Some(y); break; } }
        k = x.sup;
    }
    let y = match found.or_else(|| c.default_method(m.name, m.sig)) {
        Some(y) => unsafe { &*(y as *const Method) },
        None if m.access & ACC_PRIVATE != 0 => m,
        None => return Err(t.throw("Ljava/lang/IncompatibleClassChangeError;", &format!("Class {} does not implement interface method {}", c.java_name(), m.full()))),
    };
    t.icache[slot] = [a, b, y as *const _ as usize];
    Ok(y)
}

// ---- инициализация классов ----

static INIT: (Mutex<()>, Condvar) = (Mutex::new(()), Condvar::new());

#[inline(always)]
pub fn init_class(t: &mut Thread, c: &'static Class) -> R<()> { if c.ready() { Ok(()) } else { init_slow(t, c) } }

#[cold]
fn init_slow(t: &mut Thread, c: &'static Class) -> R<()> {
    loop {
        let g = t.lock(&INIT.0);
        match c.status.load(Acquire) {
            READY => return Ok(()),
            FAILED => { drop(g); return Err(t.throw("Ljava/lang/NoClassDefFoundError;", &format!("Could not initialize class {}", c.java_name()))); }
            INITING if c.init_thread.load(Relaxed) == t.id => return Ok(()),
            INITING => {
                drop(g);
                t.safe(|| {
                    let mut g = INIT.0.lock().unwrap();
                    while c.status.load(Acquire) == INITING { g = INIT.1.wait(g).unwrap(); }
                    drop(g);
                });
            }
            _ => { c.init_thread.store(t.id, Relaxed); c.status.store(INITING, Release); break; }
        }
    }
    let r = init_body(t, c);
    let g = t.lock(&INIT.0);
    c.status.store(if r.is_ok() { READY } else { FAILED }, Release);
    INIT.1.notify_all();
    drop(g);
    r
}

fn init_body(t: &mut Thread, c: &'static Class) -> R<()> {
    if !c.is_interface() {
        if let Some(s) = c.sup { init_class(t, s)?; }
        for i in &c.iftable { if !i.ready() && i.methods.iter().any(|m| !m.is_static() && !m.is_abstract()) { init_class(t, i)?; } }
    }
    static_values(t, c)?;
    if let Some(m) = c.own_method(sym(b"<clinit>"), sym(b"()V")) {
        let m: &'static Method = unsafe { &*(m as *const Method) };
        if t.call(m, &[]).is_err() {
            let e = t.take_exception();
            if class_of(e).is_subclass(find_class(t, 0, b"Ljava/lang/Error;")?) { t.exception = e; return Err(Exc); }
            let k = find_class(t, 0, b"Ljava/lang/ExceptionInInitializerError;")?;
            init_class(t, k)?;
            let o = t.new_object(k)?;
            t.call(k.method("<init>", "(Ljava/lang/Throwable;)V"), &[o, e])?;
            return Err(t.throw_ref(o));
        }
    }
    Ok(())
}

/// Начальные значения статических полей из DEX.
fn static_values(t: &mut Thread, c: &'static Class) -> R<()> {
    let (Some(f), Some(def)) = (c.dex, c.def) else { return Ok(()) };
    if def.static_values_off == 0 { return Ok(()); }
    let mut p = crate::dex::Cur { b: f.dex.bytes(), at: def.static_values_off as usize };
    let n = p.uleb().unwrap_or(0);
    for x in c.fields.iter().filter(|x| x.is_static()).take(n as usize) {
        let v = crate::annot::value(&mut p).map_err(|e| t.throw("Ljava/lang/ClassFormatError;", e.0))?;
        use crate::annot::Value::*;
        let v = match v {
            Int(v) => v as u64,
            Float(v) => v.to_bits() as u64,
            Double(v) => v.to_bits(),
            Bool(v) => v as u64,
            String(i) => resolve_string(t, f, i)? as u64,
            Type(i) => resolve_class(t, f, i)?.mirror() as u64,
            _ => 0,
        };
        put_raw(c.mirror(), x.off(), x.desc[0], v);
    }
    Ok(())
}

/// Записать значение поля или элемента по букве типа.
pub fn put_raw(o: Ref, off: usize, d: u8, v: u64) {
    match shift_of(d) { 0 => heap::put(o, off, v as u8), 1 => heap::put(o, off, v as u16), 2 => heap::put(o, off, v as u32), _ => heap::put(o, off, v) }
}
/// Прочитать так, как значение лежит в регистрах.
pub fn get_raw(o: Ref, off: usize, d: u8) -> u64 {
    match d {
        b'Z' => heap::get::<u8>(o, off) as u64,
        b'B' => heap::get::<i8>(o, off) as i32 as u32 as u64,
        b'C' => heap::get::<u16>(o, off) as u64,
        b'S' => heap::get::<i16>(o, off) as i32 as u32 as u64,
        b'J' | b'D' => heap::get::<u64>(o, off),
        _ => heap::get::<u32>(o, off) as u64,
    }
}

pub fn resolve_string(t: &mut Thread, f: &'static DexFile, i: u32) -> R<Ref> {
    let c = &f.strings[i as usize];
    let v = c.load(Acquire);
    if v != 0 { return Ok(v); }
    let s = match f.dex.utf16(i) { Ok(s) => s, Err(e) => return Err(t.throw("Ljava/lang/ClassFormatError;", e.0)) };
    let r = t.string16(&s)?;
    let r = t.intern(r);
    c.store(r, Release);
    Ok(r)
}

/// `new String(…)` в DEX — это StringFactory.newString…(…): строку нельзя создать пустой и заполнить потом.
pub fn string_ctor(t: &mut Thread, m: &'static Method) -> R<&'static Method> {
    let p = m.proxy_of.load(Acquire);
    if !p.is_null() { return Ok(unsafe { &*p }); }
    let f = find_class(t, 0, b"Ljava/lang/StringFactory;")?;
    init_class(t, f)?;
    let s = String::from_utf8_lossy(sym_name(m.sig)).replace(")V", ")Ljava/lang/String;");
    let n = if s.starts_with("()") { "newEmptyString" } else if s.starts_with("([B") { "newStringFromBytes" } else if s.starts_with("([C") || s.starts_with("(II[C") { "newStringFromChars" }
        else if s.starts_with("([I") { "newStringFromCodePoints" } else if s.starts_with("(Ljava/lang/StringBuffer") { "newStringFromStringBuffer" } else if s.starts_with("(Ljava/lang/StringBuilder") { "newStringFromStringBuilder" } else { "newStringFromString" };
    let x = f.method(n, &s);
    m.proxy_of.store(x as *const _ as *mut _, Release);
    Ok(x)
}

// ---- исключения ----

/// Отладка: `WR_CAUGHT=текст` — кто поймал исключение с таким текстом.
fn caught(t: &mut Thread, m: &'static Method, addr: u32) {
    static W: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    let Some(w) = W.get_or_init(|| std::env::var("WR_CAUGHT").ok()) else { return };
    if BUSY.get() { return; }
    BUSY.set(true); let e = t.exception; let s = natives::lang::stack_text(t, e); t.exception = e; BUSY.set(false);
    if s.contains(w.as_str()) { eprintln!("поймал {} @{addr:x}: {}", m.full(), s.lines().take(6).collect::<Vec<_>>().join(" | ")); }
}
fn find_handler(t: &mut Thread, m: &'static Method, pc: u32) -> Option<u32> {
    if m.tries == 0 { return None; }
    let f = m.class().dex?;
    let e = t.exception;
    let k = class_of(e);
    let code = f.dex.code(m.code_off).ok()?;
    let y = code.tries.iter().find(|y| pc >= y.start && pc < y.start + y.count as u32)?;
    for &(ty, addr) in &y.catches {
        t.exception = 0;
        let c = resolve_class(t, f, ty);
        t.exception = e; // класс из catch может отсутствовать — это не ошибка
        if let Ok(c) = c { if k.assignable(c) { caught(t, m, addr); return Some(addr); } }
    }
    y.catch_all
}

#[cold]
fn null(t: &mut Thread, what: &str) -> Exc { t.npe(what) }
#[cold]
fn bounds(t: &mut Thread, a: Ref, i: u32) -> Exc { t.throw("Ljava/lang/ArrayIndexOutOfBoundsException;", &format!("length={}; index={}", array_len(a), i as i32)) }
#[cold]
fn div0(t: &mut Thread) -> Exc { t.throw("Ljava/lang/ArithmeticException;", "divide by zero") }
#[cold]
fn cast(t: &mut Thread, o: Ref, c: &Class) -> Exc { t.throw("Ljava/lang/ClassCastException;", &format!("{} cannot be cast to {}", class_of(o).java_name(), c.java_name())) }
#[cold]
fn null_call(t: &mut Thread, m: &Method, kind: &str) -> Exc { t.npe(&format!("Attempt to invoke {kind} method '{}' on a null object reference", pretty(m))) }
#[cold]
fn null_field(t: &mut Thread, f: &Field, what: &str) -> Exc { t.npe(&format!("Attempt to {what} field '{} {}.{}' on a null object reference", java_name(f.desc), f.class().java_name(), String::from_utf8_lossy(sym_name(f.name)))) }

/// `int java.lang.String.length()`
pub fn pretty(m: &Method) -> String {
    let s = sym_name(m.sig);
    let end = s.iter().position(|&c| c == b')').unwrap();
    format!("{} {}.{}({})", java_type(&s[end + 1..]), m.class().java_name(), m.name_str(), params(s).iter().map(|p| java_type(p)).collect::<Vec<_>>().join(", "))
}
fn java_type(d: &[u8]) -> String { let n = d.iter().take_while(|&&c| c == b'[').count(); java_name(&d[n..]) + &"[]".repeat(n) }
/// Типы параметров из сигнатуры.
pub fn params(sig: &[u8]) -> Vec<&[u8]> {
    let (mut i, mut v) = (1, vec![]);
    while sig[i] != b')' {
        let s = i;
        while sig[i] == b'[' { i += 1; }
        if sig[i] == b'L' { while sig[i] != b';' { i += 1; } }
        i += 1;
        v.push(&sig[s..i]);
    }
    v
}

// ---- цикл ----

#[inline(always)]
fn wide(regs: *mut u32, i: usize) -> u64 { unsafe { *regs.add(i) as u64 | (*regs.add(i + 1) as u64) << 32 } }
#[inline(always)]
fn set_wide(regs: *mut u32, i: usize, v: u64) { unsafe { *regs.add(i) = v as u32; *regs.add(i + 1) = (v >> 32) as u32; } }

/// 64-битное чтение и запись — одним действием: Java требует этого для volatile, а выровнено у нас всегда.
#[inline(always)]
fn load64(o: Ref, off: usize) -> u64 { unsafe { (*heap::at::<AtomicU64>(o, off)).load(Relaxed) } }
#[inline(always)]
fn store64(o: Ref, off: usize, v: u64) { unsafe { (*heap::at::<AtomicU64>(o, off)).store(v, Relaxed) } }

/// Одна команда по адресу `pc` — для готового кода; результат вызова, если это вызов. Переходы сюда не попадают.
pub fn step(t: &mut Thread, m: &'static Method, regs: *mut u32, frame: &Frame, pc: usize) -> R<u64> { frame.pc.set(pc as u32); unsafe { run::<true>(t, m, regs, frame, pc) } }

/// Обработчик исключения `t.exception`, брошенного в `pc`.
pub fn handler(t: &mut Thread, m: &'static Method, pc: u32) -> Option<u32> {
    let h = find_handler(t, m, pc)?;
    // catch без move-exception: исключение никому не нужно, но и висеть в потоке не должно
    if unsafe { *m.insns.add(h as usize) } & 0xff != 0x0d { t.exception = 0; }
    Some(h)
}

unsafe fn run<const STEP: bool>(t: &mut Thread, m: &'static Method, regs: *mut u32, frame: &Frame, start: usize) -> R<u64> {
    let code = m.insns;
    let file = m.class().dex.unwrap_unchecked();
    let mut pc: usize = start;
    // результат последнего вызова
    let mut res: u64 = 0;

    macro_rules! u { ($i:expr) => { *code.add(pc + $i) }; }
    macro_rules! r { ($i:expr) => { *regs.add($i as usize) }; }
    macro_rules! ri { ($i:expr) => { *regs.add($i as usize) as i32 }; }
    macro_rules! w { ($i:expr) => { wide(regs, $i as usize) }; }
    macro_rules! wset { ($i:expr, $v:expr) => { { let v = $v; set_wide(regs, $i as usize, v) } }; }
    macro_rules! f32_ { ($i:expr) => { f32::from_bits(r!($i)) }; }
    macro_rules! f64_ { ($i:expr) => { f64::from_bits(w!($i)) }; }

    'outer: loop {
        // Exc из тела цикла: искать обработчик в этом методе
        let _e: Exc = 'catch: {
            macro_rules! tri { ($e:expr) => { match $e { Ok(v) => v, Err(e) => { break 'catch e; } } }; }
            macro_rules! save { () => { frame.pc.set(pc as u32) }; }
            macro_rules! jump { ($d:expr) => { { let d = $d as i32 as isize; if d <= 0 { save!(); t.poll(); } pc = (pc as isize + d) as usize; if d <= 0 && crate::jit::warm(m) { if let Some(r) = crate::jit::enter(t, m, regs, frame, pc as u32) { return r } } continue; } }; }

            loop {
                let ins = u!(0);
                let op = ins as u8;
                let a8 = (ins >> 8) as usize;
                let a4 = (ins >> 8 & 15) as usize;
                let b4 = (ins >> 12) as usize;

                macro_rules! next { ($n:expr) => { { if STEP { return Ok(res) } pc += $n; continue; } }; }
                macro_rules! iff { ($c:expr) => { if $c { jump!(u!(1) as i16) } else { next!(2) } }; }
                macro_rules! bin { (|$a:ident, $b:ident| $e:expr) => { { let x = u!(1); let ($a, $b) = (r!(x & 255), r!(x >> 8)); r!(a8) = $e; next!(2) } }; ($f:expr) => { { let x = u!(1); let (a, b) = (r!(x & 255), r!(x >> 8)); r!(a8) = $f(a, b); next!(2) } }; }
                macro_rules! binw { (|$a:ident, $b:ident| $e:expr) => { { let x = u!(1); let ($a, $b) = (w!(x & 255), w!(x >> 8)); wset!(a8, $e); next!(2) } }; ($f:expr) => { { let x = u!(1); let (a, b) = (w!(x & 255), w!(x >> 8)); wset!(a8, $f(a, b)); next!(2) } }; }
                macro_rules! bin2 { (|$a:ident, $b:ident| $e:expr) => { { let ($a, $b) = (r!(a4), r!(b4)); r!(a4) = $e; next!(1) } }; ($f:expr) => { { let (a, b) = (r!(a4), r!(b4)); r!(a4) = $f(a, b); next!(1) } }; }
                macro_rules! binw2 { (|$a:ident, $b:ident| $e:expr) => { { let ($a, $b) = (w!(a4), w!(b4)); wset!(a4, $e); next!(1) } }; ($f:expr) => { { let (a, b) = (w!(a4), w!(b4)); wset!(a4, $f(a, b)); next!(1) } }; }
                macro_rules! ff { ($o:tt) => { |a: u32, b: u32| (f32::from_bits(a) $o f32::from_bits(b)).to_bits() }; }
                macro_rules! dd { ($o:tt) => { |a: u64, b: u64| (f64::from_bits(a) $o f64::from_bits(b)).to_bits() }; }
                macro_rules! lit16 { (|$a:ident, $b:ident| $e:expr) => { { let ($a, $b) = (r!(b4), u!(1) as i16 as i32 as u32); r!(a4) = $e; next!(2) } }; ($f:expr) => { { let (a, b) = (r!(b4), u!(1) as i16 as i32 as u32); r!(a4) = $f(a, b); next!(2) } }; }
                macro_rules! lit8 { (|$a:ident, $b:ident| $e:expr) => { { let x = u!(1); let ($a, $b) = (r!(x & 255), (x as i16 >> 8) as i32 as u32); r!(a8) = $e; next!(2) } }; ($f:expr) => { { let x = u!(1); let (a, b) = (r!(x & 255), (x as i16 >> 8) as i32 as u32); r!(a8) = $f(a, b); next!(2) } }; }
                macro_rules! divi { ($a:expr, $b:expr, $f:ident) => { { let (a, b) = ($a as i32, $b as i32); if b == 0 { save!(); break 'catch div0(t); } a.$f(b) as u32 } }; }
                macro_rules! divl { ($a:expr, $b:expr, $f:ident) => { { let (a, b) = ($a as i64, $b as i64); if b == 0 { save!(); break 'catch div0(t); } a.$f(b) as u64 } }; }
                macro_rules! aget { ($ty:ty, $cv:expr) => { {
                    let x = u!(1);
                    let (a, i) = (r!(x & 255), r!(x >> 8));
                    if a == 0 { save!(); break 'catch null(t, "Attempt to read from null array"); }
                    if i >= heap::get::<u32>(a, 8) { save!(); break 'catch bounds(t, a, i); }
                    r!(a8) = $cv(heap::get::<$ty>(a, ARRAY_DATA + i as usize * std::mem::size_of::<$ty>()));
                    next!(2)
                } }; }
                macro_rules! aput { ($ty:ty) => { {
                    let x = u!(1);
                    let (a, i) = (r!(x & 255), r!(x >> 8));
                    if a == 0 { save!(); break 'catch null(t, "Attempt to write to null array"); }
                    if i >= heap::get::<u32>(a, 8) { save!(); break 'catch bounds(t, a, i); }
                    heap::put::<$ty>(a, ARRAY_DATA + i as usize * std::mem::size_of::<$ty>(), r!(a8) as $ty);
                    next!(2)
                } }; }
                macro_rules! ifield { ($what:expr) => { {
                    let p = file.fields.get_unchecked(u!(1) as usize).load(Acquire);
                    let f = if !p.is_null() { &*p } else { save!(); tri!(resolve_field(t, file, u!(1) as u32)) };
                    let o = r!(b4);
                    if o == 0 { save!(); break 'catch null_field(t, f, $what); }
                    (f, o)
                } }; }
                macro_rules! sfield { () => { {
                    let p = file.fields.get_unchecked(u!(1) as usize).load(Acquire);
                    let f = if !p.is_null() { &*p } else { save!(); tri!(resolve_field(t, file, u!(1) as u32)) };
                    let c = f.class();
                    if !c.ready() { save!(); tri!(init_class(t, c)); }
                    (f, c.mirror())
                } }; }
                macro_rules! rd { ($f:expr, $e:expr) => { { let v = $e; if $f.volatile() { fence(SeqCst); } v } }; }
                macro_rules! wr { ($f:expr, $e:expr) => { { if $f.volatile() { fence(SeqCst); $e; fence(SeqCst); } else { $e } } }; }
                macro_rules! invoke_op { ($kind:expr, $range:expr) => { {
                    save!();
                    let mi = u!(1) as usize;
                    let p = file.methods.get_unchecked(mi).load(Acquire);
                    let mut x: &'static Method = if !p.is_null() { &*p } else { tri!(resolve_method(t, file, mi as u32)) };
                    let mut buf = [0u32; 6];
                    let args: *const u32 = if $range { regs.add(u!(2) as usize) } else {
                        let n = b4;
                        let l = u!(2) as usize;
                        buf[0] = r!(l & 15);
                        if n > 1 { buf[1] = r!(l >> 4 & 15); if n > 2 { buf[2] = r!(l >> 8 & 15); if n > 3 { buf[3] = r!(l >> 12); if n > 4 { buf[4] = r!(a4); } } } }
                        buf.as_ptr()
                    };
                    match $kind {
                        0 | 4 => {
                            let o = *args;
                            if o == 0 { break 'catch null_call(t, x, if $kind == 0 { "virtual" } else { "interface" }); }
                            x = tri!(select(t, class_of(o), x));
                        }
                        1 => {
                            if *args == 0 { break 'catch null_call(t, x, "super"); }
                            if x.class().is_interface() { if x.is_abstract() { x = tri!(select(t, class_of(*args), x)); } }
                            else if x.vindex != NO_INDEX { x = m.class().sup.unwrap().vtable[x.vindex as usize]; }
                        }
                        2 => {
                            let o = *args;
                            if o == 0 { break 'catch null_call(t, x, "direct"); }
                            if std::ptr::eq(x.class(), known().string) && x.is_ctor() {
                                let y = tri!(string_ctor(t, x));
                                let s = tri!(invoke(t, y, args.add(1))) as u32;
                                // заготовка строки могла разойтись по регистрам
                                for i in 0..m.registers { if r!(i) == o { r!(i) = s; } }
                                next!(3)
                            }
                        }
                        _ => { let c = x.class(); if !c.ready() { tri!(init_class(t, c)); } }
                    }
                    res = tri!(invoke(t, x, args));
                    next!(3)
                } }; }

                match op {
                    0x00 => next!(1),
                    0x01 | 0x07 => { r!(a4) = r!(b4); next!(1) }
                    0x02 | 0x08 => { r!(a8) = r!(u!(1)); next!(2) }
                    0x03 | 0x09 => { r!(u!(1)) = r!(u!(2)); next!(3) }
                    0x04 => { wset!(a4, w!(b4)); next!(1) }
                    0x05 => { wset!(a8, w!(u!(1))); next!(2) }
                    0x06 => { wset!(u!(1), w!(u!(2))); next!(3) }
                    0x0a | 0x0c => { r!(a8) = res as u32; next!(1) }
                    0x0b => { wset!(a8, res); next!(1) }
                    0x0d => { r!(a8) = t.take_exception(); next!(1) }
                    0x0e => return Ok(0),
                    0x0f | 0x11 => return Ok(r!(a8) as u64),
                    0x10 => return Ok(w!(a8)),
                    0x12 => { r!(a4) = (ins as i16 >> 12) as i32 as u32; next!(1) }
                    0x13 => { r!(a8) = u!(1) as i16 as i32 as u32; next!(2) }
                    0x14 => { r!(a8) = u!(1) as u32 | (u!(2) as u32) << 16; next!(3) }
                    0x15 => { r!(a8) = (u!(1) as u32) << 16; next!(2) }
                    0x16 => { wset!(a8, u!(1) as i16 as i64 as u64); next!(2) }
                    0x17 => { wset!(a8, (u!(1) as u32 | (u!(2) as u32) << 16) as i32 as i64 as u64); next!(3) }
                    0x18 => { wset!(a8, u!(1) as u64 | (u!(2) as u64) << 16 | (u!(3) as u64) << 32 | (u!(4) as u64) << 48); next!(5) }
                    0x19 => { wset!(a8, (u!(1) as u64) << 48); next!(2) }
                    0x1a => { save!(); r!(a8) = tri!(resolve_string(t, file, u!(1) as u32)); next!(2) }
                    0x1b => { save!(); r!(a8) = tri!(resolve_string(t, file, u!(1) as u32 | (u!(2) as u32) << 16)); next!(3) }
                    0x1c => { save!(); r!(a8) = tri!(resolve_class(t, file, u!(1) as u32)).mirror(); next!(2) }
                    0x1d => { save!(); let o = r!(a8); if o == 0 { break 'catch null(t, "Null reference used for synchronization (monitor-enter)"); } monitor_enter(t, o); next!(1) }
                    0x1e => { save!(); let o = r!(a8); if o == 0 { break 'catch null(t, "Null reference used for synchronization (monitor-exit)"); } tri!(monitor_exit(t, o)); next!(1) }
                    0x1f => {
                        let o = r!(a8);
                        if o != 0 {
                            save!();
                            let c = tri!(resolve_class(t, file, u!(1) as u32));
                            if !class_of(o).assignable(c) { break 'catch cast(t, o, c); }
                        }
                        next!(2)
                    }
                    0x20 => { save!(); let c = tri!(resolve_class(t, file, u!(1) as u32)); let o = r!(b4); r!(a4) = (o != 0 && class_of(o).assignable(c)) as u32; next!(2) }
                    0x21 => { let a = r!(b4); if a == 0 { save!(); break 'catch null(t, "Attempt to get length of null array"); } r!(a4) = array_len(a) as u32; next!(1) }
                    0x22 => {
                        save!();
                        let c = tri!(resolve_class(t, file, u!(1) as u32));
                        if !c.ready() { tri!(init_class(t, c)); }
                        if c.access & (ACC_ABSTRACT | ACC_INTERFACE) != 0 { break 'catch t.throw("Ljava/lang/InstantiationError;", &c.java_name()); }
                        r!(a8) = if std::ptr::eq(c, known().string) { tri!(t.string16(&[])) } else { tri!(t.new_object(c)) };
                        next!(2)
                    }
                    0x23 => { save!(); let c = tri!(resolve_class(t, file, u!(1) as u32)); r!(a4) = tri!(t.new_array(c, ri!(b4))); next!(2) }
                    0x24 | 0x25 => {
                        save!();
                        let c = tri!(resolve_class(t, file, u!(1) as u32));
                        let n = if op == 0x24 { b4 } else { a8 };
                        let a = tri!(t.new_array(c, n as i32));
                        for i in 0..n {
                            let k = if op == 0x25 { u!(2) as usize + i } else if i == 4 { a4 } else { u!(2) as usize >> (4 * i) & 15 };
                            heap::put(a, ARRAY_DATA + i * 4, r!(k));
                        }
                        res = a as u64;
                        next!(3)
                    }
                    0x26 => {
                        let a = r!(a8);
                        if a == 0 { save!(); break 'catch null(t, "Attempt to fill null array"); }
                        let p = code.offset(pc as isize + (u!(1) as u32 | (u!(2) as u32) << 16) as i32 as isize);
                        let (sz, n) = (*p.add(1) as usize, *p.add(2) as usize | (*p.add(3) as usize) << 16);
                        if n > array_len(a) { save!(); break 'catch bounds(t, a, n as u32); }
                        std::ptr::copy_nonoverlapping(p.add(4) as *const u8, heap::at::<u8>(a, ARRAY_DATA), n * sz);
                        next!(3)
                    }
                    0x27 => { save!(); let o = r!(a8); if o == 0 { break 'catch null(t, "Attempt to throw null"); } break 'catch t.throw_ref(o); }
                    0x28 => jump!(ins as i16 >> 8),
                    0x29 => jump!(u!(1) as i16),
                    0x2a => jump!(u!(1) as u32 | (u!(2) as u32) << 16),
                    0x2b => {
                        let p = code.offset(pc as isize + (u!(1) as u32 | (u!(2) as u32) << 16) as i32 as isize);
                        let n = *p.add(1) as u32;
                        let first = (*p.add(2) as u32 | (*p.add(3) as u32) << 16) as i32;
                        let i = ri!(a8).wrapping_sub(first) as u32;
                        if i < n { let q = p.add(4 + i as usize * 2); jump!(*q as u32 | (*q.add(1) as u32) << 16) }
                        next!(3)
                    }
                    0x2c => {
                        let p = code.offset(pc as isize + (u!(1) as u32 | (u!(2) as u32) << 16) as i32 as isize);
                        let n = *p.add(1) as usize;
                        let key = |i: usize| { let q = p.add(2 + i * 2); (*q as u32 | (*q.add(1) as u32) << 16) as i32 };
                        let v = ri!(a8);
                        let (mut lo, mut hi) = (0, n);
                        while lo < hi { let k = (lo + hi) / 2; if key(k) < v { lo = k + 1 } else { hi = k } }
                        if lo < n && key(lo) == v { jump!(key(n + lo)) }
                        next!(3)
                    }
                    0x2d | 0x2e => { let x = u!(1); let (a, b) = (f32_!(x & 255), f32_!(x >> 8)); r!(a8) = if a == b { 0 } else if a > b { 1 } else if a < b { -1i32 as u32 } else if op == 0x2d { -1i32 as u32 } else { 1 }; next!(2) }
                    0x2f | 0x30 => { let x = u!(1); let (a, b) = (f64_!(x & 255), f64_!(x >> 8)); r!(a8) = if a == b { 0 } else if a > b { 1 } else if a < b { -1i32 as u32 } else if op == 0x2f { -1i32 as u32 } else { 1 }; next!(2) }
                    0x31 => { let x = u!(1); r!(a8) = (w!(x & 255) as i64).cmp(&(w!(x >> 8) as i64)) as i32 as u32; next!(2) }
                    0x32 => iff!(r!(a4) == r!(b4)),
                    0x33 => iff!(r!(a4) != r!(b4)),
                    0x34 => iff!(ri!(a4) < ri!(b4)),
                    0x35 => iff!(ri!(a4) >= ri!(b4)),
                    0x36 => iff!(ri!(a4) > ri!(b4)),
                    0x37 => iff!(ri!(a4) <= ri!(b4)),
                    0x38 => iff!(r!(a8) == 0),
                    0x39 => iff!(r!(a8) != 0),
                    0x3a => iff!(ri!(a8) < 0),
                    0x3b => iff!(ri!(a8) >= 0),
                    0x3c => iff!(ri!(a8) > 0),
                    0x3d => iff!(ri!(a8) <= 0),
                    0x44 | 0x46 => aget!(u32, |v| v),
                    0x45 => {
                        let x = u!(1);
                        let (a, i) = (r!(x & 255), r!(x >> 8));
                        if a == 0 { save!(); break 'catch null(t, "Attempt to read from null array"); }
                        if i >= heap::get::<u32>(a, 8) { save!(); break 'catch bounds(t, a, i); }
                        wset!(a8, load64(a, ARRAY_DATA + i as usize * 8));
                        next!(2)
                    }
                    0x47 => aget!(u8, |v| v as u32),
                    0x48 => aget!(i8, |v| v as i32 as u32),
                    0x49 => aget!(u16, |v| v as u32),
                    0x4a => aget!(i16, |v| v as i32 as u32),
                    0x4b => aput!(u32),
                    0x4d => {
                        let x = u!(1);
                        let (a, i) = (r!(x & 255), r!(x >> 8));
                        if a == 0 { save!(); break 'catch null(t, "Attempt to write to null array"); }
                        if i >= heap::get::<u32>(a, 8) { save!(); break 'catch bounds(t, a, i); }
                        let v = r!(a8);
                        if v != 0 {
                            let e = class_of(a).elem.unwrap_unchecked();
                            let c = class_of(v);
                            if !std::ptr::eq(e, c) && !c.assignable(e) { save!(); break 'catch t.throw("Ljava/lang/ArrayStoreException;", &format!("{} cannot be stored in an array of type {}", c.type_name(), class_of(a).type_name())); }
                        }
                        heap::put(a, ARRAY_DATA + i as usize * 4, v);
                        next!(2)
                    }
                    0x4c => {
                        let x = u!(1);
                        let (a, i) = (r!(x & 255), r!(x >> 8));
                        if a == 0 { save!(); break 'catch null(t, "Attempt to write to null array"); }
                        if i >= heap::get::<u32>(a, 8) { save!(); break 'catch bounds(t, a, i); }
                        store64(a, ARRAY_DATA + i as usize * 8, w!(a8));
                        next!(2)
                    }
                    0x4e | 0x4f => aput!(u8),
                    0x50 | 0x51 => aput!(u16),
                    0x52 | 0x54 => { let (f, o) = ifield!("read from"); r!(a4) = rd!(f, heap::get::<u32>(o, f.off())); next!(2) }
                    0x53 => { let (f, o) = ifield!("read from"); wset!(a4, rd!(f, load64(o, f.off()))); next!(2) }
                    0x55 => { let (f, o) = ifield!("read from"); r!(a4) = rd!(f, heap::get::<u8>(o, f.off())) as u32; next!(2) }
                    0x56 => { let (f, o) = ifield!("read from"); r!(a4) = rd!(f, heap::get::<i8>(o, f.off())) as i32 as u32; next!(2) }
                    0x57 => { let (f, o) = ifield!("read from"); r!(a4) = rd!(f, heap::get::<u16>(o, f.off())) as u32; next!(2) }
                    0x58 => { let (f, o) = ifield!("read from"); r!(a4) = rd!(f, heap::get::<i16>(o, f.off())) as i32 as u32; next!(2) }
                    0x59 | 0x5b => { let (f, o) = ifield!("write to"); let v = r!(a4); wr!(f, heap::put(o, f.off(), v)); next!(2) }
                    0x5a => { let (f, o) = ifield!("write to"); let v = w!(a4); wr!(f, store64(o, f.off(), v)); next!(2) }
                    0x5c | 0x5d => { let (f, o) = ifield!("write to"); let v = r!(a4) as u8; wr!(f, heap::put(o, f.off(), v)); next!(2) }
                    0x5e | 0x5f => { let (f, o) = ifield!("write to"); let v = r!(a4) as u16; wr!(f, heap::put(o, f.off(), v)); next!(2) }
                    0x60 | 0x62 => { let (f, o) = sfield!(); r!(a8) = rd!(f, heap::get::<u32>(o, f.off())); next!(2) }
                    0x61 => { let (f, o) = sfield!(); wset!(a8, rd!(f, load64(o, f.off()))); next!(2) }
                    0x63 => { let (f, o) = sfield!(); r!(a8) = rd!(f, heap::get::<u8>(o, f.off())) as u32; next!(2) }
                    0x64 => { let (f, o) = sfield!(); r!(a8) = rd!(f, heap::get::<i8>(o, f.off())) as i32 as u32; next!(2) }
                    0x65 => { let (f, o) = sfield!(); r!(a8) = rd!(f, heap::get::<u16>(o, f.off())) as u32; next!(2) }
                    0x66 => { let (f, o) = sfield!(); r!(a8) = rd!(f, heap::get::<i16>(o, f.off())) as i32 as u32; next!(2) }
                    0x67 | 0x69 => { let (f, o) = sfield!(); let v = r!(a8); wr!(f, heap::put(o, f.off(), v)); next!(2) }
                    0x68 => { let (f, o) = sfield!(); let v = w!(a8); wr!(f, store64(o, f.off(), v)); next!(2) }
                    0x6a | 0x6b => { let (f, o) = sfield!(); let v = r!(a8) as u8; wr!(f, heap::put(o, f.off(), v)); next!(2) }
                    0x6c | 0x6d => { let (f, o) = sfield!(); let v = r!(a8) as u16; wr!(f, heap::put(o, f.off(), v)); next!(2) }
                    0x6e => invoke_op!(0, false),
                    0x6f => invoke_op!(1, false),
                    0x70 => invoke_op!(2, false),
                    0x71 => invoke_op!(3, false),
                    0x72 => invoke_op!(4, false),
                    0x74 => invoke_op!(0, true),
                    0x75 => invoke_op!(1, true),
                    0x76 => invoke_op!(2, true),
                    0x77 => invoke_op!(3, true),
                    0x78 => invoke_op!(4, true),
                    0x7b => { r!(a4) = (r!(b4)).wrapping_neg(); next!(1) }
                    0x7c => { r!(a4) = !r!(b4); next!(1) }
                    0x7d => { wset!(a4, w!(b4).wrapping_neg()); next!(1) }
                    0x7e => { wset!(a4, !w!(b4)); next!(1) }
                    0x7f => { r!(a4) = r!(b4) ^ 1 << 31; next!(1) }
                    0x80 => { wset!(a4, w!(b4) ^ 1 << 63); next!(1) }
                    0x81 => { wset!(a4, ri!(b4) as i64 as u64); next!(1) }
                    0x82 => { r!(a4) = (ri!(b4) as f32).to_bits(); next!(1) }
                    0x83 => { wset!(a4, (ri!(b4) as f64).to_bits()); next!(1) }
                    0x84 => { r!(a4) = w!(b4) as u32; next!(1) }
                    0x85 => { r!(a4) = (w!(b4) as i64 as f32).to_bits(); next!(1) }
                    0x86 => { wset!(a4, (w!(b4) as i64 as f64).to_bits()); next!(1) }
                    0x87 => { r!(a4) = f32_!(b4) as i32 as u32; next!(1) }
                    0x88 => { wset!(a4, f32_!(b4) as i64 as u64); next!(1) }
                    0x89 => { wset!(a4, (f32_!(b4) as f64).to_bits()); next!(1) }
                    0x8a => { r!(a4) = f64_!(b4) as i32 as u32; next!(1) }
                    0x8b => { wset!(a4, f64_!(b4) as i64 as u64); next!(1) }
                    0x8c => { r!(a4) = (f64_!(b4) as f32).to_bits(); next!(1) }
                    0x8d => { r!(a4) = r!(b4) as i8 as i32 as u32; next!(1) }
                    0x8e => { r!(a4) = r!(b4) as u16 as u32; next!(1) }
                    0x8f => { r!(a4) = r!(b4) as i16 as i32 as u32; next!(1) }
                    0x90 => bin!(u32::wrapping_add),
                    0x91 => bin!(u32::wrapping_sub),
                    0x92 => bin!(u32::wrapping_mul),
                    0x93 => bin!(|a, b| divi!(a, b, wrapping_div)),
                    0x94 => bin!(|a, b| divi!(a, b, wrapping_rem)),
                    0x95 => bin!(|a, b| a & b),
                    0x96 => bin!(|a, b| a | b),
                    0x97 => bin!(|a, b| a ^ b),
                    0x98 => bin!(|a: u32, b: u32| a.wrapping_shl(b)),
                    0x99 => bin!(|a: u32, b: u32| (a as i32).wrapping_shr(b) as u32),
                    0x9a => bin!(|a: u32, b: u32| a.wrapping_shr(b)),
                    0x9b => binw!(u64::wrapping_add),
                    0x9c => binw!(u64::wrapping_sub),
                    0x9d => binw!(u64::wrapping_mul),
                    0x9e => binw!(|a, b| divl!(a, b, wrapping_div)),
                    0x9f => binw!(|a, b| divl!(a, b, wrapping_rem)),
                    0xa0 => binw!(|a, b| a & b),
                    0xa1 => binw!(|a, b| a | b),
                    0xa2 => binw!(|a, b| a ^ b),
                    0xa3 => { let x = u!(1); let v = w!(x & 255).wrapping_shl(r!(x >> 8)); wset!(a8, v); next!(2) }
                    0xa4 => { let x = u!(1); let v = (w!(x & 255) as i64).wrapping_shr(r!(x >> 8)) as u64; wset!(a8, v); next!(2) }
                    0xa5 => { let x = u!(1); let v = w!(x & 255).wrapping_shr(r!(x >> 8)); wset!(a8, v); next!(2) }
                    0xa6 => bin!(ff!(+)),
                    0xa7 => bin!(ff!(-)),
                    0xa8 => bin!(ff!(*)),
                    0xa9 => bin!(ff!(/)),
                    0xaa => bin!(ff!(%)),
                    0xab => binw!(dd!(+)),
                    0xac => binw!(dd!(-)),
                    0xad => binw!(dd!(*)),
                    0xae => binw!(dd!(/)),
                    0xaf => binw!(dd!(%)),
                    0xb0 => bin2!(u32::wrapping_add),
                    0xb1 => bin2!(u32::wrapping_sub),
                    0xb2 => bin2!(u32::wrapping_mul),
                    0xb3 => bin2!(|a, b| divi!(a, b, wrapping_div)),
                    0xb4 => bin2!(|a, b| divi!(a, b, wrapping_rem)),
                    0xb5 => bin2!(|a, b| a & b),
                    0xb6 => bin2!(|a, b| a | b),
                    0xb7 => bin2!(|a, b| a ^ b),
                    0xb8 => bin2!(|a: u32, b: u32| a.wrapping_shl(b)),
                    0xb9 => bin2!(|a: u32, b: u32| (a as i32).wrapping_shr(b) as u32),
                    0xba => bin2!(|a: u32, b: u32| a.wrapping_shr(b)),
                    0xbb => binw2!(u64::wrapping_add),
                    0xbc => binw2!(u64::wrapping_sub),
                    0xbd => binw2!(u64::wrapping_mul),
                    0xbe => binw2!(|a, b| divl!(a, b, wrapping_div)),
                    0xbf => binw2!(|a, b| divl!(a, b, wrapping_rem)),
                    0xc0 => binw2!(|a, b| a & b),
                    0xc1 => binw2!(|a, b| a | b),
                    0xc2 => binw2!(|a, b| a ^ b),
                    0xc3 => { let v = w!(a4).wrapping_shl(r!(b4)); wset!(a4, v); next!(1) }
                    0xc4 => { let v = (w!(a4) as i64).wrapping_shr(r!(b4)) as u64; wset!(a4, v); next!(1) }
                    0xc5 => { let v = w!(a4).wrapping_shr(r!(b4)); wset!(a4, v); next!(1) }
                    0xc6 => bin2!(ff!(+)),
                    0xc7 => bin2!(ff!(-)),
                    0xc8 => bin2!(ff!(*)),
                    0xc9 => bin2!(ff!(/)),
                    0xca => bin2!(ff!(%)),
                    0xcb => binw2!(dd!(+)),
                    0xcc => binw2!(dd!(-)),
                    0xcd => binw2!(dd!(*)),
                    0xce => binw2!(dd!(/)),
                    0xcf => binw2!(dd!(%)),
                    0xd0 => lit16!(u32::wrapping_add),
                    0xd1 => lit16!(|a: u32, b: u32| b.wrapping_sub(a)),
                    0xd2 => lit16!(u32::wrapping_mul),
                    0xd3 => lit16!(|a, b| divi!(a, b, wrapping_div)),
                    0xd4 => lit16!(|a, b| divi!(a, b, wrapping_rem)),
                    0xd5 => lit16!(|a, b| a & b),
                    0xd6 => lit16!(|a, b| a | b),
                    0xd7 => lit16!(|a, b| a ^ b),
                    0xd8 => lit8!(u32::wrapping_add),
                    0xd9 => lit8!(|a: u32, b: u32| b.wrapping_sub(a)),
                    0xda => lit8!(u32::wrapping_mul),
                    0xdb => lit8!(|a, b| divi!(a, b, wrapping_div)),
                    0xdc => lit8!(|a, b| divi!(a, b, wrapping_rem)),
                    0xdd => lit8!(|a, b| a & b),
                    0xde => lit8!(|a, b| a | b),
                    0xdf => lit8!(|a, b| a ^ b),
                    0xe0 => lit8!(|a: u32, b: u32| a.wrapping_shl(b)),
                    0xe1 => lit8!(|a: u32, b: u32| (a as i32).wrapping_shr(b) as u32),
                    0xe2 => lit8!(|a: u32, b: u32| a.wrapping_shr(b)),
                    0xfa | 0xfb => {
                        save!();
                        let mut buf = [0u32; 8];
                        let args: *const u32 = if op == 0xfb { regs.add(u!(2) as usize) } else {
                            let l = u!(2) as usize;
                            for i in 0..4 { buf[i] = r!(l >> (4 * i) & 15); }
                            buf[4] = r!(a4);
                            buf.as_ptr()
                        };
                        res = tri!(crate::handles::polymorphic(t, file, u!(1) as u32, u!(3) as u32, args));
                        next!(4)
                    }
                    0xfc | 0xfd => {
                        save!();
                        let mut buf = [0u32; 8];
                        let args: *const u32 = if op == 0xfd { regs.add(u!(2) as usize) } else {
                            let l = u!(2) as usize;
                            for i in 0..4 { buf[i] = r!(l >> (4 * i) & 15); }
                            buf[4] = r!(a4);
                            buf.as_ptr()
                        };
                        res = tri!(crate::handles::custom(t, m.class(), file, u!(1) as u32, args));
                        next!(3)
                    }
                    0xfe => { save!(); r!(a8) = tri!(crate::handles::const_handle(t, m.class(), file, u!(1) as u32)); next!(2) }
                    0xff => { save!(); r!(a8) = tri!(crate::handles::const_type(t, file, u!(1) as u32)); next!(2) }
                    _ => { save!(); break 'catch t.throw("Ljava/lang/VerifyError;", &format!("опкод {op:#x} в {} @{pc:#x}, длина {:?}", m.full(), insn::width(std::slice::from_raw_parts(code, m.insns_len as usize), pc))); }
                }
            }
        };
        if STEP { return Err(Exc) }
        match handler(t, m, frame.pc.get()) {
            Some(h) => { pc = h as usize; continue 'outer; }
            None => return Err(Exc),
        }
    }
}
