//! java.lang: объекты, строки, потоки, исключения, математика.
use super::*;
use crate::{gc, heap, interp, jmethod, joff, posix, vm};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

fn epoch() -> Instant { static E: OnceLock<Instant> = OnceLock::new(); *E.get_or_init(Instant::now) }
pub fn now_nanos() -> i64 { epoch().elapsed().as_nanos() as i64 + 10_000_000_000 }
pub fn now_millis() -> i64 { SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as i64 }

/// Байт в объекте вместе с заголовком.
pub fn size_of_object(o: Ref) -> usize {
    let c = class_of(o);
    if c.is_array() { ARRAY_DATA + (array_len(o) << c.shift) }
    else if std::ptr::eq(c, known().string) { STR_DATA + if str_narrow(o).is_some() { str_len(o) } else { str_len(o) * 2 } }
    else { c.size as usize }
}

fn clone(t: &mut Thread, o: Ref) -> R<Ref> {
    let (c, n) = (class_of(o), size_of_object(o));
    let r = t.alloc_raw(n)?;
    unsafe { std::ptr::copy_nonoverlapping(heap::at::<u8>(o, 8), heap::at::<u8>(r, 8), n - 8) };
    heap::put(r, 0, c.mirror());
    if c.finalizable { gc::add_finalizer(t, r)?; }
    Ok(r)
}

fn range(t: &mut Thread, what: &str, from: i32, n: i32, len: usize) -> R<()> {
    if from < 0 || n < 0 || from as i64 + n as i64 > len as i64 { return Err(t.throw("Ljava/lang/StringIndexOutOfBoundsException;", &format!("{what}: offset={from}, length={n}, size={len}"))); }
    Ok(())
}

pub fn arraycopy(t: &mut Thread, a: A) -> R<u64> {
    let (s, sp, d, dp, n) = (a.r(0), a.i(1), a.r(2), a.i(3), a.i(4));
    if s == 0 { return Err(t.npe("src == null")); }
    if d == 0 { return Err(t.npe("dst == null")); }
    let (cs, cd) = (class_of(s), class_of(d));
    let (Some(es), Some(ed)) = (cs.elem, cd.elem) else {
        let bad = if cs.elem.is_none() { ("source", cs) } else { ("destination", cd) };
        return Err(t.throw("Ljava/lang/ArrayStoreException;", &format!("{} of type {} is not an array", bad.0, bad.1.java_name())));
    };
    if sp < 0 || dp < 0 || n < 0 || sp as i64 + n as i64 > array_len(s) as i64 || dp as i64 + n as i64 > array_len(d) as i64 {
        return Err(t.throw("Ljava/lang/ArrayIndexOutOfBoundsException;", &format!("src.length={} srcPos={sp} dst.length={} dstPos={dp} length={n}", array_len(s), array_len(d))));
    }
    if es.prim != ed.prim { return Err(t.throw("Ljava/lang/ArrayStoreException;", &format!("Incompatible types: src={}, dst={}", cs.type_name(), cd.type_name()))); }
    if es.prim == 0 && !es.assignable(ed) {
        for i in 0..n as usize {
            let v = array::<Ref>(s)[sp as usize + i];
            if v != 0 && !class_of(v).assignable(ed) {
                return Err(t.throw("Ljava/lang/ArrayStoreException;", &format!("source[{}] of type {} cannot be stored in destination array of type {}", sp as usize + i, class_of(v).type_name(), cd.type_name())));
            }
            array_mut::<Ref>(d)[dp as usize + i] = v;
        }
        return Ok(0);
    }
    let sh = cs.shift;
    unsafe { std::ptr::copy(heap::at::<u8>(s, ARRAY_DATA + ((sp as usize) << sh)), heap::at::<u8>(d, ARRAY_DATA + ((dp as usize) << sh)), (n as usize) << sh) };
    Ok(0)
}

// ---- исключения и стек ----

/// Снимок стека: пары (метод, место). Кадры самого создания исключения отброшены.
fn snapshot(t: &mut Thread) -> R<Ref> {
    let mut v: Vec<u64> = vec![];
    let mut f = t.frame;
    let thr = known().throwable;
    let mut skipping = true;
    while !f.is_null() {
        let x = unsafe { &*f };
        f = x.prev;
        if skipping {
            let k = x.method.class();
            if k.is_subclass(thr) && (x.method.is_ctor() || matches!(sym_name(x.method.name), b"fillInStackTrace" | b"nativeFillInStackTrace")) { continue; }
            skipping = false;
        }
        v.push(x.method as *const _ as u64);
        v.push(x.pc.get() as u64);
        if v.len() > 2048 { break; }
    }
    let a = t.array_of("J", v.len())?;
    array_mut::<u64>(a).copy_from_slice(&v);
    Ok(a)
}
fn elements(t: &mut Thread, v: &[u64]) -> R<Ref> {
    let out = t.array_of("Ljava/lang/StackTraceElement;", v.len() / 2)?;
    for (i, p) in v.chunks(2).enumerate() {
        let m: &'static Method = unsafe { &*(p[0] as *const Method) };
        let c = m.class();
        let name = t.string(&c.java_name())?;
        let mn = t.string(&m.name_str())?;
        let (mut file, mut line) = (0, -1);
        if let (Some(d), Some(def)) = (c.dex, c.def) {
            if def.source != crate::dex::NO_INDEX { if let Ok(s) = d.dex.string(def.source) { file = t.string(&String::from_utf8_lossy(s.0))?; } }
            if m.is_native() { line = -2; } else if m.code_off != 0 { line = d.dex.code_head(m.code_off).map_or(-1, |h| d.dex.line(h.debug_off, p[1] as u32)); }
        }
        let e = new_with(t, "Ljava/lang/StackTraceElement;", "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;I)V", &[name, mn, file, line as u32])?;
        array_mut::<Ref>(out)[i] = e;
    }
    Ok(out)
}
/// Кадр номер `n`, считая с 0 — самого нативного метода.
fn caller(t: &Thread, n: usize) -> Option<&'static Method> {
    let mut f = t.frame;
    for _ in 0..n { if f.is_null() { return None; } f = unsafe { (*f).prev }; }
    if f.is_null() { None } else { Some(unsafe { (*f).method }) }
}

// ---- потоки ----

fn thread_of(o: Ref) -> Option<&'static Shared> { threads().into_iter().find(|s| s.object.load(Relaxed) == o) }

fn start_thread(t: &mut Thread, o: Ref, stack: i64) -> R<()> {
    let g = gc::global(o);
    let size = (stack.max(0) as usize).max(NATIVE_STACK);
    // isAlive() сразу после start() обязан отвечать «да»: ждём, пока поток запишет nativePeer
    let (up, ready) = std::sync::mpsc::channel::<()>();
    let r = std::thread::Builder::new().stack_size(size).spawn(move || {
        let t = Thread::attach();
        let o = gc::global_get(g);
        t.object = o;
        t.shared.object.store(o, Relaxed);
        gc::global_free(g);
        crate::prof::name(&crate::thread::text(heap::get(o, known().thread.field("name", "Ljava/lang/String;").off())));
        heap::put(o, known().thread.field("nativePeer", "J").off(), t.shared as *const _ as u64);
        let _ = up.send(());
        let _ = run_thread(t, o);
        t.safe(crate::arm::leave);
        t.detach();
    });
    if r.is_err() { gc::global_free(g); return Err(t.throw("Ljava/lang/OutOfMemoryError;", "pthread_create failed")); }
    let _ = t.safe(|| ready.recv());
    Ok(())
}
fn run_thread(t: &mut Thread, o: Ref) -> R<()> {
    let k = known().thread;
    if heap::get::<u8>(o, k.field("unparkedBeforeStart", "Z").off()) != 0 { unpark(t.shared); }
    let _ = t.call_virtual(k.method("run", "()V"), &[o]);
    finish_thread(t)
}
/// Конец потока: непойманное исключение, группа, те, кто ждёт join().
pub fn finish_thread(t: &mut Thread) -> R<()> {
    let (o, k) = (t.object, known().thread);
    if t.exception != 0 {
        let e = t.take_exception();
        let _ = t.call(k.method("dispatchUncaughtException", "(Ljava/lang/Throwable;)V"), &[o, e]);
        t.exception = 0;
    }
    let group: Ref = heap::get(o, k.field("group", "Ljava/lang/ThreadGroup;").off());
    if group != 0 {
        let m = jmethod!(t, "Ljava/lang/ThreadGroup;", "threadTerminated", "(Ljava/lang/Thread;)V");
        let _ = t.call(m, &[group, o]);
        t.exception = 0;
        heap::put::<Ref>(o, k.field("group", "Ljava/lang/ThreadGroup;").off(), 0);
    }
    let lock: Ref = heap::get(o, k.field("lock", "Ljava/lang/Object;").off());
    monitor_enter(t, lock);
    heap::put::<u64>(o, k.field("nativePeer", "J").off(), 0);
    let _ = notify(t, lock, true);
    let _ = monitor_exit(t, lock);
    Ok(())
}

fn duration(ms: i64, ns: i32) -> Duration { Duration::from_millis(ms.max(0) as u64) + Duration::from_nanos(ns.max(0) as u64) }

// ---- строки ----

/// Подстрока без проверок.
pub fn substring(t: &mut Thread, s: Ref, from: usize, n: usize) -> R<Ref> {
    match str_narrow(s) {
        Some(_) => {
            let r = t.alloc_raw(STR_DATA + n)?;
            heap::put(r, 0, known().string.mirror());
            heap::put(r, 8, (n as u32) << 1);
            unsafe { std::ptr::copy_nonoverlapping(heap::at::<u8>(s, STR_DATA + from), heap::at::<u8>(r, STR_DATA), n) };
            Ok(r)
        }
        None => t.string16(&str_wide(s)[from..from + n].to_vec()),
    }
}
pub fn str_eq(a: Ref, b: Ref) -> bool {
    if a == b { return true; }
    if heap::get::<u32>(a, 8) != heap::get::<u32>(b, 8) { return false; }
    let n = str_len(a) << (heap::get::<u32>(a, 8) & 1);
    unsafe { std::slice::from_raw_parts(heap::at::<u8>(a, STR_DATA), n) == std::slice::from_raw_parts(heap::at::<u8>(b, STR_DATA), n) }
}
fn hash(s: Ref) -> i32 {
    let h: i32 = heap::get(s, 12);
    if h != 0 || str_len(s) == 0 { return h; }
    let h = match str_narrow(s) {
        Some(b) => b.iter().fold(0i32, |h, &c| h.wrapping_mul(31).wrapping_add(c as i32)),
        None => str_wide(s).iter().fold(0i32, |h, &c| h.wrapping_mul(31).wrapping_add(c as i32)),
    };
    heap::put(s, 12, h);
    h
}
fn find_str(s: Ref, p: Ref, from: i32) -> i32 {
    let (n, m) = (str_len(s) as i32, str_len(p) as i32);
    let from = from.max(0);
    if m == 0 { return from.min(n); }
    if m > n || from > n - m { return -1; }
    if let (Some(a), Some(b)) = (str_narrow(s), str_narrow(p)) {
        let f = b[0];
        let a = &a[from as usize..];
        return (0..=a.len() - b.len()).find(|&i| a[i] == f && &a[i..i + b.len()] == b).map_or(-1, |i| i as i32 + from);
    }
    let (a, b) = (chars(s), chars(p));
    (from..=n - m).find(|&i| a[i as usize..(i + m) as usize] == b[..]).unwrap_or(-1)
}
fn starts(s: Ref, p: Ref, at: i32) -> bool {
    let (n, m) = (str_len(s), str_len(p));
    if at < 0 || at as usize + m > n { return false; }
    (0..m).all(|i| char_at(s, at as usize + i) == char_at(p, i))
}

/// Байты в строку по правилам UTF-8 из Android: каждая неверная последовательность — U+FFFD.
pub fn utf8_to_utf16(b: &[u8]) -> Vec<u16> {
    if b.is_ascii() { return b.iter().map(|&x| x as u16).collect(); }
    String::from_utf8_lossy(b).encode_utf16().collect()
}

fn round_even(v: f64) -> f64 { v.round_ties_even() }
fn ieee_rem(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() || a.is_infinite() || b == 0.0 { return f64::NAN; }
    if b.is_infinite() { return a; }
    let b = b.abs();
    let r = a.abs() % b;
    let half = b / 2.0;
    let r = if r > half || (r == half && ((a.abs() - r) / b) % 2.0 == 1.0) { r - b } else { r };
    if a.is_sign_negative() { -r } else { r }
}

macro_rules! math1 { ($c:literal, $($n:literal => $f:expr),* $(,)?) => { &[$((concat!("Ljava/lang/", $c, ";->", $n, "(D)D"), { let n: Native = |_, a| { let f: fn(f64) -> f64 = $f; Ok(f(a.d(0)).to_bits()) }; n })),*] as Table }; }

/// Тригонометрия — как в bionic (FreeBSD msun), чтобы последняя цифра совпадала на любом компьютере.
const MATH: Table = math1!("Math", "acos" => libm::acos, "asin" => libm::asin, "atan" => libm::atan, "cbrt" => libm::cbrt, "ceil" => f64::ceil, "cos" => libm::cos, "cosh" => libm::cosh, "exp" => f64::exp, "expm1" => f64::exp_m1,
    "floor" => f64::floor, "log" => f64::ln, "log10" => libm::log10, "log1p" => libm::log1p, "rint" => round_even, "sin" => libm::sin, "sinh" => libm::sinh, "sqrt" => f64::sqrt, "tan" => libm::tan, "tanh" => libm::tanh);
const STRICT: Table = math1!("StrictMath", "acos" => libm::acos, "asin" => libm::asin, "atan" => libm::atan, "cbrt" => libm::cbrt, "ceil" => f64::ceil, "cos" => libm::cos, "cosh" => libm::cosh, "exp" => f64::exp, "expm1" => f64::exp_m1,
    "floor" => f64::floor, "log" => f64::ln, "log10" => libm::log10, "log1p" => libm::log1p, "rint" => round_even, "sin" => libm::sin, "sinh" => libm::sinh, "sqrt" => f64::sqrt, "tan" => libm::tan, "tanh" => libm::tanh);

/// Степень как в Java: 1 в степени NaN — NaN.
fn pow(a: f64, b: f64) -> f64 { if b.is_nan() || (a.abs() == 1.0 && b.is_infinite()) { f64::NAN } else { a.powf(b) } }

const BASE: Table = &[
    ("Ljava/lang/Object;->identityHashCodeNative(Ljava/lang/Object;)I", |_, a| Ok(identity_hash(a.r(0)) as u64)),
    ("Ljava/lang/Object;->internalClone()Ljava/lang/Object;", |t, a| Ok(clone(t, a.r(0))? as u64)),
    ("Ljava/lang/Object;->notify()V", |t, a| { notify(t, a.r(0), false)?; Ok(0) }),
    ("Ljava/lang/Object;->notifyAll()V", |t, a| { notify(t, a.r(0), true)?; Ok(0) }),
    ("Ljava/lang/Object;->wait(JI)V", |t, a| {
        let (ms, ns) = (a.j(1), a.i(3));
        if ms < 0 || !(0..=999_999).contains(&ns) { return Err(t.throw("Ljava/lang/IllegalArgumentException;", &format!("timeout arguments out of range: ms={ms} ns={ns}"))); }
        wait(t, a.r(0), if ms == 0 && ns == 0 { None } else { Some(duration(ms, ns)) })?;
        Ok(0)
    }),

    ("Ljava/lang/System;->arraycopy(Ljava/lang/Object;ILjava/lang/Object;II)V", arraycopy),
    ("Ljava/lang/System;->arraycopyBooleanUnchecked([ZI[ZII)V", arraycopy),
    ("Ljava/lang/System;->arraycopyByteUnchecked([BI[BII)V", arraycopy),
    ("Ljava/lang/System;->arraycopyCharUnchecked([CI[CII)V", arraycopy),
    ("Ljava/lang/System;->arraycopyDoubleUnchecked([DI[DII)V", arraycopy),
    ("Ljava/lang/System;->arraycopyFloatUnchecked([FI[FII)V", arraycopy),
    ("Ljava/lang/System;->arraycopyIntUnchecked([II[III)V", arraycopy),
    ("Ljava/lang/System;->arraycopyLongUnchecked([JI[JII)V", arraycopy),
    ("Ljava/lang/System;->arraycopyShortUnchecked([SI[SII)V", arraycopy),
    ("Ljava/lang/System;->currentTimeMillis()J", |_, _| Ok(now_millis() as u64)),
    ("Ljava/lang/System;->nanoTime()J", |_, _| Ok(now_nanos() as u64)),
    ("Ljava/lang/System;->log(CLjava/lang/String;Ljava/lang/Throwable;)V", |t, a| {
        let mut s = format!("{}/System: {}", a.r(0) as u8 as char, text(a.r(1)));
        if a.r(2) != 0 { s += &format!("\n{}", stack_text(t, a.r(2))); }
        eprintln!("{s}");
        Ok(0)
    }),
    ("Ljava/lang/System;->mapLibraryName(Ljava/lang/String;)Ljava/lang/String;", |t, a| { if a.r(0) == 0 { return Err(t.npe("nickname == null")); } Ok(t.string(&format!("lib{}.so", text(a.r(0))))? as u64) }),
    ("Ljava/lang/System;->setErr0(Ljava/io/PrintStream;)V", |t, a| { set_static(t, "err", "Ljava/io/PrintStream;", a.r(0)) }),
    ("Ljava/lang/System;->setOut0(Ljava/io/PrintStream;)V", |t, a| { set_static(t, "out", "Ljava/io/PrintStream;", a.r(0)) }),
    ("Ljava/lang/System;->setIn0(Ljava/io/InputStream;)V", |t, a| { set_static(t, "in", "Ljava/io/InputStream;", a.r(0)) }),
    ("Ljava/lang/System;->specialProperties()[Ljava/lang/String;", |t, _| {
        let v = [format!("user.dir={}", posix::cwd()), "android.zlib.version=1.2.11".into(), "android.openssl.version=OpenSSL 1.1.1 (compatible; BoringSSL)".into(), format!("java.library.path={}", vm::config().lib_path)];
        Ok(t.string_array(&v)? as u64)
    }),
    ("Ljava/lang/ProcessEnvironment;->environ()[[B", |t, _| {
        let v = vm::config().env.clone();
        let out = t.array_of("[B", v.len() * 2)?;
        for (i, (k, x)) in v.iter().enumerate() {
            let b = t.new_bytes(k.as_bytes())?;
            array_mut::<Ref>(out)[i * 2] = b;
            let b = t.new_bytes(x.as_bytes())?;
            array_mut::<Ref>(out)[i * 2 + 1] = b;
        }
        Ok(out as u64)
    }),

    ("Ljava/lang/Runtime;->nativeExit(I)V", |_, a| { vm::exit(a.i(0)) }),
    ("Ljava/lang/Runtime;->nativeGc()V", |t, _| { crate::prof::asked(t); gc::collect_as(t, true); Ok(0) }),
    ("Ljava/lang/Runtime;->runFinalization0()V", |t, _| { let m = jmethod!(t, "Ljava/lang/ref/FinalizerReference;", "finalizeAllEnqueued", "(J)V"); t.call(m, &[0, 0]) }),
    ("Ljava/lang/Runtime;->freeMemory()J", |_, _| Ok((heap::LIVE.load(Relaxed) / 2).max(12 << 20).saturating_sub(heap::SINCE_GC.load(Relaxed)) as u64)),
    ("Ljava/lang/Runtime;->totalMemory()J", |_, _| Ok((heap::LIVE.load(Relaxed) + (heap::LIVE.load(Relaxed) / 2).max(12 << 20)) as u64)),
    ("Ljava/lang/Runtime;->maxMemory()J", |_, _| Ok(vm::config().max_heap)),
    ("Ljava/lang/Runtime;->nativeLoad(Ljava/lang/String;Ljava/lang/ClassLoader;Ljava/lang/Class;)Ljava/lang/String;", |t, a| { let r = vm::load_library(t, &text(a.r(0)), a.r(1)); match r { Ok(()) => Ok(0), Err(e) => Ok(t.string(&e)? as u64) } }),

    ("Ljava/lang/Thread;->currentThread()Ljava/lang/Thread;", |t, _| Ok(t.object as u64)),
    ("Ljava/lang/Thread;->getNativeTid()I", |t, _| Ok(t.id as u64)),
    ("Ljava/lang/Thread;->holdsLock(Ljava/lang/Object;)Z", |t, a| { if a.r(0) == 0 { return Err(t.npe("object == null")); } Ok(holds_lock(t, a.r(0)) as u64) }),
    ("Ljava/lang/Thread;->interrupt0()V", |_, a| { if let Some(s) = thread_of(a.r(0)) { interrupt(s); } Ok(0) }),
    ("Ljava/lang/Thread;->interrupted()Z", |t, _| Ok(t.shared.interrupted.swap(false, AcqRel) as u64)),
    ("Ljava/lang/Thread;->isInterrupted()Z", |t, a| Ok(if a.r(0) == t.object { t.shared.interrupted.load(Acquire) } else { thread_of(a.r(0)).is_some_and(|s| s.interrupted.load(Acquire)) } as u64)),
    ("Ljava/lang/Thread;->nativeCreate(Ljava/lang/Thread;JZ)V", |t, a| { start_thread(t, a.r(0), a.j(1))?; Ok(0) }),
    ("Ljava/lang/Thread;->nativeGetStatus(Z)I", |_, a| Ok(match thread_of(a.r(0)) {
        // порядок Thread.State: NEW, RUNNABLE, BLOCKED, WAITING, TIMED_WAITING, TERMINATED
        Some(s) => [1, 2, 3, 4, 5][s.state.load(Relaxed) as usize],
        None => if a.b(1) { 5 } else { 0 },
    })),
    ("Ljava/lang/Thread;->setNativeName(Ljava/lang/String;)V", |t, a| { if a.r(0) == t.object { crate::prof::name(&crate::thread::text(a.r(1))); } Ok(0) }),
    ("Ljava/lang/Thread;->setPriority0(I)V", |_, _| Ok(0)),
    ("Ljava/lang/Thread;->sleep(Ljava/lang/Object;JI)V", |t, a| { sleep(t, duration(a.j(1), a.i(3)))?; Ok(0) }),
    ("Ljava/lang/Thread;->yield()V", |t, _| { t.poll(); std::thread::yield_now(); Ok(0) }),

    ("Ljava/lang/Throwable;->nativeFillInStackTrace()Ljava/lang/Object;", |t, _| Ok(snapshot(t)? as u64)),
    ("Ljava/lang/Throwable;->nativeGetStackTrace(Ljava/lang/Object;)[Ljava/lang/StackTraceElement;", |t, a| { if a.r(0) == 0 { return Ok(0); } let v = array::<u64>(a.r(0)).to_vec(); Ok(elements(t, &v)? as u64) }),
    ("Ldalvik/system/VMStack;->getCallingClassLoader()Ljava/lang/ClassLoader;", |t, _| Ok(caller(t, 2).map_or(0, |m| m.class().loader()) as u64)),
    ("Ldalvik/system/VMStack;->getStackClass2()Ljava/lang/Class;", |t, _| Ok(caller(t, 3).map_or(0, |m| m.class().mirror()) as u64)),
    ("Ldalvik/system/VMStack;->getClosestUserClassLoader()Ljava/lang/ClassLoader;", |t, _| {
        let mut f = t.frame;
        while !f.is_null() { let x = unsafe { &*f }; let l = x.method.class().loader(); if l != 0 { return Ok(l as u64); } f = x.prev; }
        Ok(0)
    }),
    ("Ldalvik/system/VMStack;->getThreadStackTrace(Ljava/lang/Thread;)[Ljava/lang/StackTraceElement;", |t, a| {
        let mut v: Vec<u64> = vec![];
        let who = a.r(0);
        if who == t.object {
            let mut f = t.frame;
            while !f.is_null() { let x = unsafe { &*f }; v.push(x.method as *const _ as u64); v.push(x.pc.get() as u64); f = x.prev; }
        } else {
            t.stop_world(|_| if let Some(s) = thread_of(who) {
                let mut f = unsafe { (*(s.thread.load(Relaxed) as *mut Thread)).frame };
                while !f.is_null() { let x = unsafe { &*f }; v.push(x.method as *const _ as u64); v.push(x.pc.get() as u64); f = x.prev; }
            });
        }
        Ok(elements(t, &v)? as u64)
    }),
    ("Ldalvik/system/VMStack;->fillStackTraceElements(Ljava/lang/Thread;[Ljava/lang/StackTraceElement;)I", |_, _| Ok(0)),

    ("Ljava/lang/Math;->pow(DD)D", |_, a| Ok(pow(a.d(0), a.d(2)).to_bits())),
    ("Ljava/lang/Math;->atan2(DD)D", |_, a| Ok(libm::atan2(a.d(0), a.d(2)).to_bits())),
    ("Ljava/lang/Math;->hypot(DD)D", |_, a| Ok(libm::hypot(a.d(0), a.d(2)).to_bits())),
    ("Ljava/lang/Math;->IEEEremainder(DD)D", |_, a| Ok(ieee_rem(a.d(0), a.d(2)).to_bits())),
    ("Ljava/lang/StrictMath;->pow(DD)D", |_, a| Ok(pow(a.d(0), a.d(2)).to_bits())),
    ("Ljava/lang/StrictMath;->atan2(DD)D", |_, a| Ok(libm::atan2(a.d(0), a.d(2)).to_bits())),
    ("Ljava/lang/StrictMath;->hypot(DD)D", |_, a| Ok(libm::hypot(a.d(0), a.d(2)).to_bits())),
    ("Ljava/lang/StrictMath;->IEEEremainder(DD)D", |_, a| Ok(ieee_rem(a.d(0), a.d(2)).to_bits())),
    ("Ljava/lang/Double;->doubleToRawLongBits(D)J", |_, a| Ok(a.j(0) as u64)),
    ("Ljava/lang/Double;->longBitsToDouble(J)D", |_, a| Ok(a.j(0) as u64)),
    ("Ljava/lang/Float;->floatToRawIntBits(F)I", |_, a| Ok(a.r(0) as u64)),
    ("Ljava/lang/Float;->intBitsToFloat(I)F", |_, a| Ok(a.r(0) as u64)),

    ("Ljava/lang/String;->charAt(I)C", |t, a| { let (s, i) = (a.r(0), a.r(1)); if i as usize >= str_len(s) { return Err(t.throw("Ljava/lang/StringIndexOutOfBoundsException;", &format!("length={}; index={}", str_len(s), i as i32))); } Ok(char_at(s, i as usize) as u64) }),
    ("Ljava/lang/String;->length()I", |_, a| Ok(str_len(a.r(0)) as u64)),
    ("Ljava/lang/String;->isEmpty()Z", |_, a| Ok((str_len(a.r(0)) == 0) as u64)),
    ("Ljava/lang/String;->hashCode()I", |_, a| Ok(hash(a.r(0)) as u64)),
    ("Ljava/lang/String;->equals(Ljava/lang/Object;)Z", |_, a| Ok((a.r(1) != 0 && std::ptr::eq(class_of(a.r(1)), known().string) && str_eq(a.r(0), a.r(1))) as u64)),
    ("Ljava/lang/String;->startsWith(Ljava/lang/String;)Z", |t, a| { if a.r(1) == 0 { return Err(t.npe("prefix == null")); } Ok(starts(a.r(0), a.r(1), 0) as u64) }),
    ("Ljava/lang/String;->startsWith(Ljava/lang/String;I)Z", |t, a| { if a.r(1) == 0 { return Err(t.npe("prefix == null")); } Ok(starts(a.r(0), a.r(1), a.i(2)) as u64) }),
    ("Ljava/lang/String;->endsWith(Ljava/lang/String;)Z", |t, a| { if a.r(1) == 0 { return Err(t.npe("suffix == null")); } Ok(starts(a.r(0), a.r(1), str_len(a.r(0)) as i32 - str_len(a.r(1)) as i32) as u64) }),
    ("Ljava/lang/String;->indexOf(II)I", |_, a| {
        let (s, c, from) = (a.r(0), a.r(1), a.i(2).max(0) as usize);
        let n = str_len(s);
        if c > 0xffff {
            let mut b = [0; 2];
            let Some(ch) = char::from_u32(c) else { return Ok(-1i64 as u64) };
            ch.encode_utf16(&mut b);
            return Ok((from..n.saturating_sub(1)).find(|&i| char_at(s, i) == b[0] && char_at(s, i + 1) == b[1]).map_or(-1i64, |i| i as i64) as u64);
        }
        Ok(match str_narrow(s) { Some(b) => if c > 127 || from >= n { None } else { b[from..].iter().position(|&x| x as u32 == c).map(|i| i + from) }, None => (from..n).find(|&i| char_at(s, i) as u32 == c) }.map_or(-1i64, |i| i as i64) as u64)
    }),
    ("Ljava/lang/String;->indexOf(Ljava/lang/String;I)I", |t, a| { if a.r(1) == 0 { return Err(t.npe("str == null")); } Ok(find_str(a.r(0), a.r(1), a.i(2)) as i64 as u64) }),
    ("Ljava/lang/String;->indexOf(Ljava/lang/String;)I", |t, a| { if a.r(1) == 0 { return Err(t.npe("str == null")); } Ok(find_str(a.r(0), a.r(1), 0) as i64 as u64) }),
    ("Ljava/lang/String;->compareTo(Ljava/lang/String;)I", |t, a| {
        let (x, y) = (a.r(0), a.r(1));
        if y == 0 { return Err(t.npe("rhs == null")); }
        let (n, m) = (str_len(x), str_len(y));
        for i in 0..n.min(m) { let d = char_at(x, i) as i32 - char_at(y, i) as i32; if d != 0 { return Ok(d as u64); } }
        Ok((n as i32 - m as i32) as u64)
    }),
    ("Ljava/lang/String;->concat(Ljava/lang/String;)Ljava/lang/String;", |t, a| {
        let (x, y) = (a.r(0), a.r(1));
        if y == 0 { return Err(t.npe("string arg == null")); }
        if str_len(y) == 0 { return Ok(x as u64); }
        let mut v = chars(x);
        v.extend(chars(y));
        Ok(t.string16(&v)? as u64)
    }),
    ("Ljava/lang/String;->doReplace(CC)Ljava/lang/String;", |t, a| { let (o, n) = (a.r(1) as u16, a.r(2) as u16); let v: Vec<u16> = chars(a.r(0)).into_iter().map(|c| if c == o { n } else { c }).collect(); Ok(t.string16(&v)? as u64) }),
    ("Ljava/lang/String;->fastSubstring(II)Ljava/lang/String;", |t, a| Ok(substring(t, a.r(0), a.u(1), a.u(2))? as u64)),
    ("Ljava/lang/String;->intern()Ljava/lang/String;", |t, a| Ok(t.intern(a.r(0)) as u64)),
    ("Ljava/lang/String;->toCharArray()[C", |t, a| {
        let n = str_len(a.r(0));
        let r = t.array_of("C", n)?;
        let out = array_mut::<u16>(r);
        match str_narrow(a.r(0)) { Some(b) => for (o, &c) in out.iter_mut().zip(b) { *o = c as u16; }, None => out.copy_from_slice(str_wide(a.r(0))) }
        Ok(r as u64)
    }),
    ("Ljava/lang/String;->getCharsNoCheck(II[CI)V", |_, a| {
        let (s, from, to, at) = (a.r(0), a.u(1), a.u(2), a.u(4));
        let out = &mut array_mut::<u16>(a.r(3))[at..at + (to - from)];
        match str_narrow(s) { Some(b) => for (o, &c) in out.iter_mut().zip(&b[from..to]) { *o = c as u16; }, None => out.copy_from_slice(&str_wide(s)[from..to]) }
        Ok(0)
    }),
    ("Ljava/lang/StringFactory;->newStringFromBytes([BIII)Ljava/lang/String;", |t, a| {
        if a.r(0) == 0 { return Err(t.npe("data == null")); }
        let (hi, at, n) = (a.i(1), a.i(2), a.i(3));
        range(t, "newStringFromBytes", at, n, array_len(a.r(0)))?;
        let v: Vec<u16> = array::<u8>(a.r(0))[at as usize..(at + n) as usize].iter().map(|&b| b as u16 | (hi as u16) << 8).collect();
        Ok(t.string16(&v)? as u64)
    }),
    ("Ljava/lang/StringFactory;->newStringFromChars(II[C)Ljava/lang/String;", |t, a| { let v = array::<u16>(a.r(2))[a.u(0)..a.u(0) + a.u(1)].to_vec(); Ok(t.string16(&v)? as u64) }),
    ("Ljava/lang/StringFactory;->newStringFromString(Ljava/lang/String;)Ljava/lang/String;", |t, a| { if a.r(0) == 0 { return Err(t.npe("toCopy == null")); } Ok(substring(t, a.r(0), 0, str_len(a.r(0)))? as u64) }),

    ("Llibcore/util/CharsetUtils;->asciiBytesToChars([BII[C)V", |_, a| { let (at, n) = (a.u(1), a.u(2)); for (o, &b) in array_mut::<u16>(a.r(3)).iter_mut().zip(&array::<u8>(a.r(0))[at..at + n]) { *o = if b > 127 { 0xfffd } else { b as u16 }; } Ok(0) }),
    ("Llibcore/util/CharsetUtils;->isoLatin1BytesToChars([BII[C)V", |_, a| { let (at, n) = (a.u(1), a.u(2)); for (o, &b) in array_mut::<u16>(a.r(3)).iter_mut().zip(&array::<u8>(a.r(0))[at..at + n]) { *o = b as u16; } Ok(0) }),
    ("Llibcore/util/CharsetUtils;->toAsciiBytes(Ljava/lang/String;II)[B", |t, a| { let v: Vec<u8> = (a.u(1)..a.u(1) + a.u(2)).map(|i| { let c = char_at(a.r(0), i); if c > 127 { b'?' } else { c as u8 } }).collect(); Ok(t.new_bytes(&v)? as u64) }),
    ("Llibcore/util/CharsetUtils;->toIsoLatin1Bytes(Ljava/lang/String;II)[B", |t, a| { let v: Vec<u8> = (a.u(1)..a.u(1) + a.u(2)).map(|i| { let c = char_at(a.r(0), i); if c > 255 { b'?' } else { c as u8 } }).collect(); Ok(t.new_bytes(&v)? as u64) }),
    ("Llibcore/util/CharsetUtils;->toUtf8Bytes(Ljava/lang/String;II)[B", |t, a| {
        let (s, at, n) = (a.r(0), a.u(1), a.u(2));
        if let Some(b) = str_narrow(s) { return Ok(t.new_bytes(&b[at..at + n])? as u64); }
        let mut v = String::with_capacity(n * 2);
        for c in char::decode_utf16(str_wide(s)[at..at + n].iter().copied()) { v.push(c.unwrap_or('?')); }
        Ok(t.new_bytes(v.as_bytes())? as u64)
    }),

    ("Ljava/lang/ref/Reference;->getReferent()Ljava/lang/Object;", |t, a| Ok(heap::get::<Ref>(a.r(0), joff!(t, "Ljava/lang/ref/Reference;", "referent", "Ljava/lang/Object;")) as u64)),
    ("Ljava/lang/ref/FinalizerReference;->getReferent()Ljava/lang/Object;", |t, a| Ok(heap::get::<Ref>(a.r(0), joff!(t, "Ljava/lang/ref/Reference;", "referent", "Ljava/lang/Object;")) as u64)),
    ("Ljava/lang/ref/Reference;->clearReferent()V", |t, a| { heap::put::<Ref>(a.r(0), joff!(t, "Ljava/lang/ref/Reference;", "referent", "Ljava/lang/Object;"), 0); Ok(0) }),
    ("Ljava/lang/ref/FinalizerReference;->makeCircularListIfUnenqueued()Z", |t, a| { let p = joff!(t, "Ljava/lang/ref/Reference;", "pendingNext", "Ljava/lang/ref/Reference;"); let ok = heap::get::<Ref>(a.r(0), p) == 0; if ok { heap::put(a.r(0), p, a.r(0)); } Ok(ok as u64) }),
    ("Llibcore/util/NativeAllocationRegistry;->applyFreeFunction(JJ)V", |_, a| { let (f, p) = (a.j(0), a.j(2)); if f != 0 { unsafe { std::mem::transmute::<usize, extern "C" fn(usize)>(f as usize)(p as usize) } } Ok(0) }),

    ("Ldalvik/system/VMRuntime;->getCurrentInstructionSet()Ljava/lang/String;", |t, _| Ok(t.string("arm64")? as u64)),
    ("Ldalvik/system/VMRuntime;->vmInstructionSet()Ljava/lang/String;", |t, _| Ok(t.string("arm64")? as u64)),
    ("Ldalvik/system/VMRuntime;->vmLibrary()Ljava/lang/String;", |t, _| Ok(t.string("libart.so")? as u64)),
    ("Ldalvik/system/VMRuntime;->vmVersion()Ljava/lang/String;", |t, _| Ok(t.string("2.1.0")? as u64)),
    ("Ldalvik/system/VMRuntime;->bootClassPath()Ljava/lang/String;", |t, _| Ok(t.string(&vm::config().boot_names.join(":"))? as u64)),
    ("Ldalvik/system/VMRuntime;->classPath()Ljava/lang/String;", |t, _| Ok(t.string(&vm::config().class_path)? as u64)),
    ("Ldalvik/system/VMRuntime;->properties()[Ljava/lang/String;", |t, _| Ok(t.string_array(&vm::config().properties)? as u64)),
    ("Ldalvik/system/VMRuntime;->getTargetHeapUtilization()F", |_, _| Ok(0.75f32.to_bits() as u64)),
    ("Ldalvik/system/VMRuntime;->getFinalizerTimeoutMs()J", |_, _| Ok(10000)),
    ("Ldalvik/system/VMRuntime;->getNotifyNativeInterval()I", |_, _| Ok(384)),
    ("Ldalvik/system/VMRuntime;->is64Bit()Z", |_, _| Ok(1)),
    ("Ldalvik/system/VMRuntime;->isCheckJniEnabled()Z", |_, _| Ok(0)),
    ("Ldalvik/system/VMRuntime;->isJavaDebuggable()Z", |_, _| Ok(0)),
    ("Ldalvik/system/VMRuntime;->isNativeDebuggable()Z", |_, _| Ok(0)),
    ("Ldalvik/system/VMRuntime;->hasBootImageSpaces()Z", |_, _| Ok(1)),
    ("Ldalvik/system/VMRuntime;->didPruneDalvikCache()Z", |_, _| Ok(0)),
    ("Ldalvik/system/VMRuntime;->isBootClassPathOnDisk(Ljava/lang/String;)Z", |_, _| Ok(1)),
    ("Ldalvik/system/VMRuntime;->isValidClassLoaderContext(Ljava/lang/String;)Z", |_, _| Ok(1)),
    ("Ldalvik/system/VMRuntime;->newNonMovableArray(Ljava/lang/Class;I)Ljava/lang/Object;", |t, a| { let c = array_of(t, of_mirror(a.r(1)))?; Ok(t.new_array(c, a.i(2))? as u64) }),
    ("Ldalvik/system/VMRuntime;->newUnpaddedArray(Ljava/lang/Class;I)Ljava/lang/Object;", |t, a| { let c = array_of(t, of_mirror(a.r(1)))?; Ok(t.new_array(c, a.i(2))? as u64) }),
    ("Ldalvik/system/VMRuntime;->addressOf(Ljava/lang/Object;)J", |_, a| Ok(if a.r(1) == 0 { 0 } else { heap::at::<u8>(a.r(1), ARRAY_DATA) as u64 })),
    ("Ldalvik/system/VMRuntime;->concurrentGC()V", |t, _| { crate::prof::asked(t); gc::collect_as(t, true); Ok(0) }),
    ("Ldalvik/system/VMRuntime;->requestConcurrentGC()V", |t, _| { crate::prof::asked(t); gc::collect_as(t, true); Ok(0) }),
    // сборку делает тот поток, которому не хватило памяти: отдельного исполнителя задач кучи нет
    ("Ldalvik/system/VMRuntime;->runHeapTasks()V", |t, _| { park(t, None); Ok(0) }),
    ("Ldalvik/system/VMRuntime;->bootCompleted()V", nop), ("Ldalvik/system/VMRuntime;->doNotInitializeInAot()V", nop), ("Ldalvik/system/VMRuntime;->nativeSetTargetHeapUtilization(F)V", nop),
    ("Ldalvik/system/VMRuntime;->registerAppInfo(Ljava/lang/String;[Ljava/lang/String;)V", nop), ("Ldalvik/system/VMRuntime;->registerSensitiveThread()V", nop), ("Ldalvik/system/VMRuntime;->resetJitCounters()V", nop),
    ("Ldalvik/system/VMRuntime;->setDedupeHiddenApiWarnings(Z)V", nop), ("Ldalvik/system/VMRuntime;->setDisabledCompatChangesNative([J)V", nop), ("Ldalvik/system/VMRuntime;->setProcessDataDirectory(Ljava/lang/String;)V", nop),
    ("Ldalvik/system/VMRuntime;->setProcessPackageName(Ljava/lang/String;)V", nop), ("Ldalvik/system/VMRuntime;->setSystemDaemonThreadPriority()V", nop), ("Ldalvik/system/VMRuntime;->setTargetSdkVersionNative(I)V", nop),
    ("Ldalvik/system/VMRuntime;->clampGrowthLimit()V", nop), ("Ldalvik/system/VMRuntime;->clearGrowthLimit()V", nop), ("Ldalvik/system/VMRuntime;->disableJitCompilation()V", nop),
    ("Ldalvik/system/VMRuntime;->notifyNativeAllocationsInternal()V", nop), ("Ldalvik/system/VMRuntime;->notifyStartupCompleted()V", nop), ("Ldalvik/system/VMRuntime;->preloadDexCaches()V", nop),
    ("Ldalvik/system/VMRuntime;->registerNativeAllocation(J)V", nop), ("Ldalvik/system/VMRuntime;->registerNativeFree(J)V", nop), ("Ldalvik/system/VMRuntime;->requestHeapTrim()V", nop),
    ("Ldalvik/system/VMRuntime;->setHiddenApiAccessLogSamplingRate(I)V", nop), ("Ldalvik/system/VMRuntime;->setHiddenApiExemptions([Ljava/lang/String;)V", nop), ("Ldalvik/system/VMRuntime;->startHeapTaskProcessor()V", nop),
    ("Ldalvik/system/VMRuntime;->startJitCompilation()V", nop), ("Ldalvik/system/VMRuntime;->stopHeapTaskProcessor()V", nop), ("Ldalvik/system/VMRuntime;->trimHeap()V", nop), ("Ldalvik/system/VMRuntime;->updateProcessState(I)V", nop),
    ("Ldalvik/system/VMDebug;->isDebuggerConnected()Z", nop), ("Ldalvik/system/VMDebug;->isDebuggingEnabled()Z", nop), ("Ldalvik/system/VMDebug;->threadCpuTimeNanos()J", |_, _| Ok(now_nanos() as u64)),
    ("Ldalvik/system/VMDebug;->getMethodTracingMode()I", nop), ("Ldalvik/system/VMDebug;->getLoadedClassCount()I", |_, _| { let mut n = 0; each_class(|_| n += 1); Ok(n) }),
    ("Ldalvik/system/VMDebug;->allowHiddenApiReflectionFrom(Ljava/lang/Class;)V", nop),
    ("Ldalvik/system/VMDebug;->getRuntimeStatInternal(I)Ljava/lang/String;", |t, a| { let v = match a.i(0) { 0 => gc::COUNT.load(Relaxed), 1 => gc::NANOS.load(Relaxed) / 1_000_000, _ => 0 }; Ok(t.string(&v.to_string())? as u64) }),
    ("Ljava/lang/VMClassLoader;->getBootClassPathEntries()[Ljava/lang/String;", |t, _| Ok(t.string_array(&vm::config().boot_names)? as u64)),
    ("Ljava/lang/VMClassLoader;->findLoadedClass(Ljava/lang/ClassLoader;Ljava/lang/String;)Ljava/lang/Class;", |t, a| { let (l, d) = (real_loader(a.r(0)), descriptor(&text(a.r(1)))); if let Some(c) = loaded(l, &d) { return Ok(c.mirror() as u64) } if l == 0 { return Ok(0) } Ok(find_in_loaders(t, l, &d)?.map_or(0, |c| c.mirror()) as u64) }),
    // других программ внутри нет: отказ — как от системы, у которой нет такого файла
    ("Ljava/lang/UNIXProcess;->forkAndExec([B[BI[BI[B[IZ)I", |t, _| Err(t.throw("Ljava/io/IOException;", "error=2, No such file or directory"))),
    ("Ljava/lang/UNIXProcess;->initIDs()V", nop), ("Ljava/lang/UNIXProcess;->waitForProcessExit(I)I", nop), ("Ljava/lang/UNIXProcess;->destroyProcess(I)V", nop),
    ("Ljava/lang/Package;->getSystemPackage0(Ljava/lang/String;)Ljava/lang/String;", nop),
    ("Ljava/lang/Package;->getSystemPackages0()[Ljava/lang/String;", |t, _| Ok(t.string_array(&[])? as u64)),
    ("Ljava/util/TimeZone;->getSystemGMTOffsetID()Ljava/lang/String;", |t, _| Ok(t.string("GMT")? as u64)),
    ("Ljava/util/TimeZone;->getSystemTimeZoneID(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;", nop),
    ("Ljava/util/concurrent/atomic/AtomicLong;->VMSupportsCS8()Z", |_, _| Ok(1)),
    ("Lsun/misc/Version;->getJdkSpecialVersion()Ljava/lang/String;", nop), ("Lsun/misc/Version;->getJvmSpecialVersion()Ljava/lang/String;", nop), ("Lsun/misc/Version;->getJdkVersionInfo()V", nop), ("Lsun/misc/Version;->getJvmVersionInfo()Z", nop),
    ("Lorg/apache/harmony/dalvik/ddmc/DdmServer;->nativeSendChunk(I[BII)V", nop), ("Lorg/apache/harmony/dalvik/ddmc/DdmVmInternal;->enableRecentAllocations(Z)V", nop), ("Lorg/apache/harmony/dalvik/ddmc/DdmVmInternal;->threadNotify(Z)V", nop),
];

pub fn nop(_: &mut Thread, _: A) -> R<u64> { Ok(0) }

fn set_static(t: &mut Thread, n: &str, d: &str, v: Ref) -> R<u64> {
    let c = find_class(t, 0, b"Ljava/lang/System;")?;
    heap::put(c.mirror(), c.field(n, d).off(), v);
    Ok(0)
}

/// `a.b.C` → `La/b/C;`, `[I` → `[I`
pub fn descriptor(name: &str) -> Vec<u8> {
    let s = name.replace('.', "/");
    if s.starts_with('[') { s.into_bytes() } else { format!("L{s};").into_bytes() }
}
/// BootClassLoader — это системный загрузчик, то есть его отсутствие.
pub fn real_loader(l: Ref) -> Ref { if l != 0 && class_of(l).desc == b"Ljava/lang/BootClassLoader;" { 0 } else { l } }

/// Исключение со стеком, как его печатает Java.
pub fn stack_text(t: &mut Thread, e: Ref) -> String {
    let keep = t.take_exception();
    let r = (|| -> R<String> {
        let sw = new_with(t, "Ljava/io/StringWriter;", "()V", &[])?;
        let pw = new_with(t, "Ljava/io/PrintWriter;", "(Ljava/io/Writer;)V", &[sw])?;
        t.call_virtual(known().throwable.method("printStackTrace", "(Ljava/io/PrintWriter;)V"), &[e, pw])?;
        let s = t.call_virtual(known().object.method("toString", "()Ljava/lang/String;"), &[sw])?;
        Ok(text(s as Ref))
    })();
    t.exception = keep;
    r.unwrap_or_else(|_| {
        t.exception = keep;
        format!("{}: {}", class_of(e).java_name(), text(heap::get(e, known().throwable.field("detailMessage", "Ljava/lang/String;").off())))
    })
}

pub static TABLE: &[(&str, Native)] = &{
    const N: usize = MATH.len() + STRICT.len() + BASE.len();
    let mut out: [(&str, Native); N] = [("", nop as Native); N];
    let (mut i, mut k) = (0, 0);
    while i < MATH.len() { out[k] = MATH[i]; i += 1; k += 1; }
    i = 0;
    while i < STRICT.len() { out[k] = STRICT[i]; i += 1; k += 1; }
    i = 0;
    while i < BASE.len() { out[k] = BASE[i]; i += 1; k += 1; }
    out
};
#[allow(unused)]
fn _keep(t: &mut Thread, c: &'static Class) -> R<()> { interp::init_class(t, c) }
