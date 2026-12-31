//! MethodHandle, VarHandle, invokedynamic.
//!
//! Слова аргументов лежат на стеке регистров потока: его сборщик просматривает, а память Rust — нет.
use crate::{
    jmethod, joff, annot::{self, Value}, class::*, dex::Cur, gc, heap::{self, Ref}, interp,
    natives::{new_with, reflect::{boxed, new_field, new_method, unboxed, unboxed_kind, widen}, two, Native},
    thread::*,
};
use std::{collections::HashMap, sync::{atomic::{AtomicU16, AtomicU32, AtomicU64, AtomicU8, Ordering::*}, Mutex}};

const FRAME: &[u8] = b"Ldalvik/system/EmulatedStackFrame;";
const MT: &str = "Ljava/lang/invoke/MethodType;";
const MH: &str = "Ljava/lang/invoke/MethodHandle;";
const VH: &str = "Ljava/lang/invoke/VarHandle;";

// виды MethodHandle (MethodHandle.INVOKE_…)
const SUPER: u32 = 1;
const DIRECT: u32 = 2;
const STATIC: u32 = 3;
const TRANSFORM: u32 = 5;
const SITE_TRANSFORM: u32 = 6;
const VAR: u32 = 7;
const VAR_EXACT: u32 = 8;
const IGET: u32 = 9;
const IPUT: u32 = 10;
const SGET: u32 = 11;
const SPUT: u32 = 12;

type Cl = &'static Class;
#[derive(Clone, PartialEq)]
struct Type { ret: *const Class, args: Vec<*const Class> }
impl Type {
    fn ret(&self) -> Cl { unsafe { &*self.ret } }
    fn arg(&self, i: usize) -> Cl { unsafe { &*self.args[i] } }
    fn words(&self) -> usize { (0..self.args.len()).map(|i| width(self.arg(i))).sum() }
    fn text(&self) -> String { format!("({}){}", self.args.iter().map(|&c| simple(unsafe { &*c })).collect::<Vec<_>>().join(","), simple(self.ret())) }
}
fn simple(c: &Class) -> String { let n = c.type_name(); n[n.rfind(['.', '$']).map_or(0, |i| i + 1)..].to_string() }
fn width(c: &Class) -> usize { if matches!(c.prim, b'J' | b'D') { 2 } else { 1 } }
fn wrong(t: &mut Thread, want: &Type, got: &Type) -> Exc { t.throw("Ljava/lang/invoke/WrongMethodTypeException;", &format!("expected {} but was {}", want.text(), got.text())) }

fn read_type(t: &mut Thread, m: Ref) -> R<Type> {
    let r: Ref = heap::get(m, joff!(t, MT, "rtype", "Ljava/lang/Class;"));
    let p: Ref = heap::get(m, joff!(t, MT, "ptypes", "[Ljava/lang/Class;"));
    Ok(Type { ret: of_mirror(r), args: array::<Ref>(p).iter().map(|&c| of_mirror(c) as *const Class).collect() })
}
fn make_type(t: &mut Thread, y: &Type) -> R<Ref> {
    let a = t.array_of("Ljava/lang/Class;", y.args.len())?;
    for i in 0..y.args.len() { array_mut::<Ref>(a)[i] = y.arg(i).mirror(); }
    let m = jmethod!(t, MT, "methodType", "(Ljava/lang/Class;[Ljava/lang/Class;)Ljava/lang/invoke/MethodType;");
    Ok(t.call(m, &[y.ret().mirror(), a])? as Ref)
}
fn proto_type(t: &mut Thread, f: &'static DexFile, p: u32) -> R<Type> {
    let (_, r, args) = f.dex.proto(p).unwrap();
    let ret = resolve_class(t, f, r)?;
    let mut v = vec![];
    for a in args { v.push(resolve_class(t, f, a as u32)? as *const Class); }
    Ok(Type { ret, args: v })
}

fn is_ref(c: &Class) -> bool { c.prim == 0 }
fn wrapper(p: u8) -> &'static [u8] {
    match p { b'Z' => b"Ljava/lang/Boolean;", b'B' => b"Ljava/lang/Byte;", b'C' => b"Ljava/lang/Character;", b'S' => b"Ljava/lang/Short;", b'I' => b"Ljava/lang/Integer;", b'F' => b"Ljava/lang/Float;", b'J' => b"Ljava/lang/Long;", b'D' => b"Ljava/lang/Double;", _ => b"Ljava/lang/Void;" }
}
fn unwrapped(c: &Class) -> Option<u8> { b"ZBCSIFJD".iter().copied().find(|&p| wrapper(p) == c.desc) }
/// Можно ли вообще превратить один тип в другой (решается по типам, без значения).
fn convertible(t: &mut Thread, from: Cl, to: Cl) -> R<bool> {
    if std::ptr::eq(from, to) || from.prim == b'V' || to.prim == b'V' { return Ok(true); }
    Ok(match (is_ref(from), is_ref(to)) {
        (true, true) => true,
        (false, false) => widen(from.prim, to.prim, 0).is_some(),
        (false, true) => find_class(t, 0, wrapper(from.prim))?.assignable(to),
        (true, false) => match unwrapped(from) { Some(p) => widen(p, to.prim, 0).is_some(), None => find_class(t, 0, wrapper(to.prim))?.assignable(from) },
    })
}
/// Типы уже проверены `convertible`.
fn convert(t: &mut Thread, from: Cl, to: Cl, v: u64) -> R<u64> {
    if std::ptr::eq(from, to) { return Ok(v); }
    if from.prim == b'V' || to.prim == b'V' { return Ok(0); }
    let o = v as Ref;
    let bad = |t: &mut Thread| t.throw("Ljava/lang/ClassCastException;", &format!("{} cannot be cast to {}", class_of(o).java_name(), to.type_name()));
    match (is_ref(from), is_ref(to)) {
        (true, true) => if o == 0 || class_of(o).assignable(to) { Ok(v) } else { Err(bad(t)) },
        (false, false) => Ok(widen(from.prim, to.prim, v).unwrap()),
        (false, true) => Ok(boxed(t, from.prim, v)? as u64),
        (true, false) => {
            if o == 0 { return Err(t.npe(&format!("Expected to unbox a '{}' primitive type but was returned null", to.type_name()))); }
            match unboxed_kind(o).and_then(|k| widen(k, to.prim, unboxed(o, k))) { Some(v) => Ok(v), None => Err(bad(t)) }
        }
    }
}
fn load(p: *const u32, c: &Class) -> u64 { unsafe { if width(c) == 2 { *p as u64 | (*p.add(1) as u64) << 32 } else { *p as u64 } } }
fn store(p: *mut u32, c: &Class, v: u64) { unsafe { *p = v as u32; if width(c) == 2 { *p.add(1) = (v >> 32) as u32; } } }

/// Место под слова на стеке регистров на время `f`.
fn scratch<T>(t: &mut Thread, n: usize, f: impl FnOnce(&mut Thread, *mut u32) -> R<T>) -> R<T> {
    t.enter()?;
    let p = t.top;
    unsafe { std::ptr::write_bytes(p, 0, n); t.top = p.add(n); }
    let r = f(t, p);
    t.top = p;
    t.depth -= 1;
    r
}
/// Переложить аргументы, приводя типы.
fn copy(t: &mut Thread, from: &Type, to: &Type, mut a: *const u32, mut b: *mut u32) -> R<()> {
    for i in 0..to.args.len() {
        let (x, y) = (from.arg(i), to.arg(i));
        let v = convert(t, x, y, load(a, x))?;
        store(b, y, v);
        unsafe { a = a.add(width(x)); b = b.add(width(y)); }
    }
    Ok(())
}
fn check(t: &mut Thread, site: &Type, to: &Type) -> R<()> {
    if site == to { return Ok(()); }
    let mut ok = site.args.len() == to.args.len() && convertible(t, to.ret(), site.ret())?;
    if ok { for i in 0..to.args.len() { ok &= convertible(t, site.arg(i), to.arg(i))?; } }
    if ok { Ok(()) } else { Err(wrong(t, to, site)) }
}

// ---- EmulatedStackFrame: ссылки в одном массиве, примитивы подряд в другом, результат последним ----

fn frame_parts(t: &mut Thread, f: Ref) -> R<(Ref, Ref, Ref)> {
    const F: &str = "Ldalvik/system/EmulatedStackFrame;";
    Ok((heap::get(f, joff!(t, F, "type", MT)), heap::get(f, joff!(t, F, "references", "[Ljava/lang/Object;")), heap::get(f, joff!(t, F, "stackFrame", "[B"))))
}
fn frame_new(t: &mut Thread, y: &Type, a: *const u32) -> R<Ref> {
    let m = make_type(t, y)?;
    let c = jmethod!(t, "Ldalvik/system/EmulatedStackFrame;", "create", "(Ljava/lang/invoke/MethodType;)Ldalvik/system/EmulatedStackFrame;");
    let f = t.call(c, &[m])? as Ref;
    let (_, refs, prims) = frame_parts(t, f)?;
    let (mut r, mut b, mut a) = (0, ARRAY_DATA, a);
    for i in 0..y.args.len() {
        let c = y.arg(i);
        let v = load(a, c);
        if is_ref(c) { array_mut::<Ref>(refs)[r] = v as Ref; r += 1; } else if width(c) == 2 { heap::put(prims, b, v); b += 8; } else { heap::put(prims, b, v as u32); b += 4; }
        a = unsafe { a.add(width(c)) };
    }
    Ok(f)
}
fn frame_load(t: &mut Thread, f: Ref, y: &Type, mut p: *mut u32) -> R<()> {
    let (_, refs, prims) = frame_parts(t, f)?;
    let (mut r, mut b) = (0, ARRAY_DATA);
    for i in 0..y.args.len() {
        let c = y.arg(i);
        let v = if is_ref(c) { r += 1; array::<Ref>(refs)[r - 1] as u64 } else if width(c) == 2 { b += 8; heap::get::<u64>(prims, b - 8) } else { b += 4; heap::get::<u32>(prims, b - 4) as u64 };
        store(p, c, v);
        p = unsafe { p.add(width(c)) };
    }
    Ok(())
}
fn frame_result(t: &mut Thread, f: Ref, c: Cl, set: Option<u64>) -> R<u64> {
    let (_, refs, prims) = frame_parts(t, f)?;
    if c.prim == b'V' { return Ok(0); }
    if is_ref(c) {
        let s = array_mut::<Ref>(refs).last_mut().unwrap();
        if let Some(v) = set { *s = v as Ref; }
        return Ok(*s as u64);
    }
    let w = 4 * width(c);
    let at = ARRAY_DATA + array_len(prims) - w;
    if let Some(v) = set { if w == 8 { heap::put(prims, at, v) } else { heap::put(prims, at, v as u32) } }
    Ok(if w == 8 { heap::get(prims, at) } else { heap::get::<u32>(prims, at) as u64 })
}

// ---- вызов MethodHandle ----

fn handle_type(t: &mut Thread, h: Ref) -> R<(Type, Type)> {
    let own: Ref = heap::get(h, joff!(t, MH, "type", MT));
    let seen: Ref = heap::get(h, joff!(t, MH, "nominalType", MT));
    let own = read_type(t, own)?;
    let seen = if seen == 0 { own.clone() } else { read_type(t, seen)? };
    Ok((own, seen))
}

/// `a` — аргументы без самого MethodHandle, типов `site`.
fn invoke_handle(t: &mut Thread, h: Ref, site: &Type, a: *const u32, exact: bool) -> R<u64> {
    if site.args.len() == 1 && site.arg(0).desc == FRAME {
        // преобразователь передаёт готовый кадр целиком
        let f = unsafe { *a };
        let kind: u32 = heap::get(h, joff!(t, MH, "handleKind", "I"));
        if kind == TRANSFORM || kind == SITE_TRANSFORM { return transform(t, h, f); }
        let y = frame_parts(t, f)?.0;
        let y = read_type(t, y)?;
        return scratch(t, y.words(), |t, p| {
            frame_load(t, f, &y, p)?;
            let v = invoke_handle(t, h, &y, p, false)?;
            frame_result(t, f, y.ret(), Some(v))?;
            Ok(0)
        });
    }
    let (own, seen) = handle_type(t, h)?;
    if exact && seen != *site { return Err(wrong(t, &seen, site)); }
    if !exact { check(t, site, &seen)?; }
    let kind: u32 = heap::get(h, joff!(t, MH, "handleKind", "I"));
    if kind == SITE_TRANSFORM {
        let f = frame_new(t, site, a)?;
        transform(t, h, f)?;
        return frame_result(t, f, site.ret(), None);
    }
    check(t, site, &own)?;
    if own == *site { return target(t, h, kind, &own, a); }
    scratch(t, own.words(), |t, p| {
        copy(t, site, &own, a, p)?;
        let v = target(t, h, kind, &own, p)?;
        convert(t, own.ret(), site.ret(), v)
    })
}
fn transform(t: &mut Thread, h: Ref, f: Ref) -> R<u64> { let m = jmethod!(t, MH, "transformInternal", "(Ldalvik/system/EmulatedStackFrame;)V"); t.call(m, &[h, f]) }

fn target(t: &mut Thread, h: Ref, kind: u32, y: &Type, a: *const u32) -> R<u64> {
    let p: u64 = heap::get(h, joff!(t, MH, "artFieldOrMethod", "J"));
    match kind {
        TRANSFORM => { let f = frame_new(t, y, a)?; transform(t, h, f)?; frame_result(t, f, y.ret(), None) }
        IGET | IPUT | SGET | SPUT => {
            let f = unsafe { &*(p as *const Field) };
            let (o, v) = if kind == IGET || kind == IPUT {
                let o = unsafe { *a };
                if o == 0 { return Err(t.npe(&format!("Attempt to {} field on a null object reference", if kind == IGET { "read from" } else { "write to" }))); }
                (o, unsafe { a.add(1) })
            } else { interp::init_class(t, f.class())?; (f.class().mirror(), a) };
            let put = kind == IPUT || kind == SPUT;
            let v = if put { load(v, y.arg(y.args.len() - 1)) } else { 0 };
            let m = if f.volatile() { if put { SET_VOLATILE } else { GET_VOLATILE } } else if put { SET } else { GET };
            Ok(access(heap::at(o, f.off()), f.desc[0], m, v, 0, false))
        }
        VAR | VAR_EXACT => {
            let v = unsafe { *a };
            if v == 0 { return Err(t.npe("Attempt to invoke a VarHandle accessor on a null object reference")); }
            let m = unsafe { &*(p as *const Method) };
            invoke_var(t, v, &m.name_str(), &Type { ret: y.ret, args: y.args[1..].to_vec() }, unsafe { a.add(1) }, kind == VAR_EXACT)
        }
        _ => {
            let mut m: &'static Method = unsafe { &*(p as *const Method) };
            if m.class().desc == b"Ljava/lang/String;" && m.is_ctor() {
                let s = interp::string_ctor(t, m)?;
                return interp::invoke(t, s, unsafe { a.add(1) });
            }
            if m.is_static() { interp::init_class(t, m.class())?; }
            if kind != STATIC {
                let o = unsafe { *a };
                if o == 0 { return Err(t.npe(&format!("Attempt to invoke virtual method '{}' on a null object reference", interp::pretty(m)))); }
                if kind == SUPER {
                    if !m.class().is_interface() { if let Some(s) = y.arg(0).sup.filter(|s| s.is_subclass(m.class())) { m = interp::select(t, s, m)?; } }
                } else if kind != DIRECT { m = interp::select(t, class_of(o), m)?; }
            }
            interp::invoke(t, m, a)
        }
    }
}

// ---- VarHandle ----

// порядок VarHandle.AccessMode: он же номер бита в accessModesBitMask
const MODES: [&str; 31] = ["get", "set", "getVolatile", "setVolatile", "getOpaque", "setOpaque", "getAcquire", "setRelease", "compareAndSet", "compareAndExchange", "compareAndExchangeAcquire", "compareAndExchangeRelease",
    "weakCompareAndSetPlain", "weakCompareAndSet", "weakCompareAndSetAcquire", "weakCompareAndSetRelease", "getAndSet", "getAndSetAcquire", "getAndSetRelease", "getAndAdd", "getAndAddAcquire", "getAndAddRelease",
    "getAndBitwiseOr", "getAndBitwiseOrRelease", "getAndBitwiseOrAcquire", "getAndBitwiseAnd", "getAndBitwiseAndRelease", "getAndBitwiseAndAcquire", "getAndBitwiseXor", "getAndBitwiseXorRelease", "getAndBitwiseXorAcquire"];
const GET: usize = 0;
const SET: usize = 1;
const GET_VOLATILE: usize = 2;
const SET_VOLATILE: usize = 3;

/// Все операции над ячейкой. `a` — новое значение (для сравнения с обменом — ожидаемое), `b` — новое. `swap` — чужой порядок байтов.
fn access(p: *mut u8, d: u8, mode: usize, a: u64, b: u64, swap: bool) -> u64 {
    macro_rules! cell {
        ($atom:ty, $int:ty) => {{
            let x = unsafe { &*(p as *const $atom) };
            let fix = |v: $int| if swap { v.swap_bytes() } else { v };
            let (a, b) = (fix(a as $int), fix(b as $int));
            let update = |f: &dyn Fn($int) -> $int| fix(x.fetch_update(SeqCst, SeqCst, |o| Some(fix(f(fix(o))))).unwrap()) as u64;
            let v = fix(a);
            match mode {
                // простое чтение и запись могут быть невыровненными
                0 => fix(unsafe { (p as *const $int).read_unaligned() }) as u64,
                1 => { unsafe { (p as *mut $int).write_unaligned(a) }; 0 }
                2 | 4 | 6 => fix(x.load(SeqCst)) as u64,
                3 | 5 | 7 => { x.store(a, SeqCst); 0 }
                8 | 12..=15 => x.compare_exchange(a, b, SeqCst, SeqCst).is_ok() as u64,
                9..=11 => fix(match x.compare_exchange(a, b, SeqCst, SeqCst) { Ok(v) | Err(v) => v }) as u64,
                16..=18 => fix(x.swap(a, SeqCst)) as u64,
                19..=21 => match d {
                    b'F' => update(&|o| (f32::from_bits(o as u32) + f32::from_bits(v as u32)).to_bits() as $int),
                    b'D' => update(&|o| (f64::from_bits(o as u64) + f64::from_bits(v as u64)).to_bits() as $int),
                    _ => update(&|o| o.wrapping_add(v)),
                },
                22..=24 => update(&|o| o | v),
                25..=27 => update(&|o| o & v),
                _ => update(&|o| o ^ v),
            }
        }};
    }
    let v = match shift_of(d) { 0 => cell!(AtomicU8, u8), 1 => cell!(AtomicU16, u16), 2 => cell!(AtomicU32, u32), _ => cell!(AtomicU64, u64) };
    if matches!(mode, 8 | 12..=15) { return v; }
    match d { b'B' => v as i8 as i32 as u32 as u64, b'S' => v as i16 as i32 as u32 as u64, _ => v }
}

fn var_type(t: &mut Thread, h: Ref, mode: usize) -> R<Type> {
    let class = |o: usize| { let m: Ref = heap::get(h, o); if m == 0 { None } else { Some(of_mirror(m) as *const Class) } };
    let var = class(joff!(t, VH, "varType", "Ljava/lang/Class;")).unwrap();
    let mut args: Vec<*const Class> = [joff!(t, VH, "coordinateType0", "Ljava/lang/Class;"), joff!(t, VH, "coordinateType1", "Ljava/lang/Class;")].into_iter().filter_map(class).collect();
    let (n, ret) = match mode {
        0 | 2 | 4 | 6 => (0, var),
        1 | 3 | 5 | 7 => (1, find_class(t, 0, b"V")? as *const Class),
        8 | 12..=15 => (2, find_class(t, 0, b"Z")? as *const Class),
        9..=11 => (2, var),
        _ => (1, var),
    };
    for _ in 0..n { args.push(var); }
    Ok(Type { ret, args })
}

fn invoke_var(t: &mut Thread, h: Ref, name: &str, site: &Type, a: *const u32, exact: bool) -> R<u64> {
    let mode = MODES.iter().position(|&m| m == name).unwrap();
    let mask: u32 = heap::get(h, joff!(t, VH, "accessModesBitMask", "I"));
    if mask >> mode & 1 == 0 { return Err(t.throw("Ljava/lang/UnsupportedOperationException;", &format!("access mode {name} is not supported"))); }
    let y = var_type(t, h, mode)?;
    if exact && y != *site { return Err(wrong(t, &y, site)); }
    check(t, site, &y)?;
    scratch(t, y.words(), |t, p| {
        copy(t, site, &y, a, p)?;
        let v = var_access(t, h, mode, &y, p)?;
        convert(t, y.ret(), site.ret(), v)
    })
}

fn var_access(t: &mut Thread, h: Ref, mode: usize, y: &Type, p: *const u32) -> R<u64> {
    let var = of_mirror(heap::get(h, joff!(t, VH, "varType", "Ljava/lang/Class;")));
    let d = var.desc[0];
    let rest = |n: usize| -> (u64, u64) {
        let q = unsafe { p.add(n) };
        let k = match mode { 0 | 2 | 4 | 6 => 0, 8..=15 => 2, _ => 1 };
        (if k > 0 { load(q, var) } else { 0 }, if k > 1 { load(unsafe { q.add(width(var)) }, var) } else { 0 })
    };
    let a = crate::natives::A(p);
    let reads = matches!(mode, 0 | 2 | 4 | 6);
    match class_of(h).desc {
        b"Ljava/lang/invoke/FieldVarHandle;" => {
            let f = unsafe { &*(heap::get::<u64>(h, joff!(t, "Ljava/lang/invoke/FieldVarHandle;", "artField", "J")) as *const Field) };
            let (o, n) = if f.is_static() { interp::init_class(t, f.class())?; (f.class().mirror(), 0) } else { (a.r(0), 1) };
            if o == 0 { return Err(t.npe("Attempt to access memory of a null object")); }
            let (x, z) = rest(n);
            Ok(access(heap::at(o, f.off()), d, mode, x, z, false))
        }
        b"Ljava/lang/invoke/ArrayElementVarHandle;" => {
            let (o, i) = (a.r(0), a.r(1));
            if o == 0 { return Err(t.npe("Attempt to access memory of a null array")); }
            if i as usize >= array_len(o) { return Err(t.throw("Ljava/lang/ArrayIndexOutOfBoundsException;", &format!("length={}; index={}", array_len(o), i as i32))); }
            let (x, z) = rest(2);
            if !reads && is_ref(var) {
                let (new, e) = (if matches!(mode, 8..=15) { z } else { x } as Ref, class_of(o).elem.unwrap());
                if new != 0 && !class_of(new).assignable(e) { return Err(t.throw("Ljava/lang/ArrayStoreException;", &format!("{} cannot be stored in an array of type {}", class_of(new).java_name(), class_of(o).type_name()))); }
            }
            Ok(access(heap::at(o, ARRAY_DATA + ((i as usize) << shift_of(d))), d, mode, x, z, false))
        }
        k => {
            let (o, i) = (a.r(0), a.i(1));
            if o == 0 { return Err(t.npe("Attempt to access memory of a null object")); }
            let size = 1usize << shift_of(d);
            let (at, n, native) = if k == b"Ljava/lang/invoke/ByteArrayViewVarHandle;" {
                (heap::at::<u8>(o, ARRAY_DATA), array_len(o), heap::get::<u8>(h, joff!(t, "Ljava/lang/invoke/ByteArrayViewVarHandle;", "nativeByteOrder", "Z")) != 0)
            } else {
                const B: &str = "Ljava/nio/ByteBuffer;";
                if !reads && heap::get::<u8>(o, joff!(t, B, "isReadOnly", "Z")) != 0 { return Err(new_exception(t, "Ljava/nio/ReadOnlyBufferException;")); }
                let hb: Ref = heap::get(o, joff!(t, B, "hb", "[B"));
                let base = if hb == 0 { heap::get::<u64>(o, joff!(t, "Ljava/nio/Buffer;", "address", "J")) as *mut u8 } else { heap::at::<u8>(hb, ARRAY_DATA + heap::get::<u32>(o, joff!(t, B, "offset", "I")) as usize) };
                (base, heap::get::<u32>(o, joff!(t, "Ljava/nio/Buffer;", "limit", "I")) as usize, heap::get::<u8>(h, joff!(t, "Ljava/lang/invoke/ByteBufferViewVarHandle;", "nativeByteOrder", "Z")) != 0)
            };
            if i < 0 || i as usize + size > n { return Err(t.throw("Ljava/lang/IndexOutOfBoundsException;", &format!("Index {i} out of bounds for length {}", (n + 1).saturating_sub(size)))); }
            let at = unsafe { at.add(i as usize) };
            if mode > 1 && at as usize % size != 0 { return Err(t.throw("Ljava/lang/IllegalStateException;", &format!("Misaligned access at index: {i}"))); }
            let (x, z) = rest(2);
            let _ = y;
            Ok(access(at, d, mode, x, z, !native))
        }
    }
}
fn new_exception(t: &mut Thread, c: &str) -> Exc { match new_with(t, c, "()V", &[]) { Ok(o) => t.throw_ref(o), Err(e) => e } }

// ---- команды DEX ----

/// invoke-polymorphic: метод MethodHandle или VarHandle с типами места вызова.
pub fn polymorphic(t: &mut Thread, f: &'static DexFile, m: u32, p: u32, a: *const u32) -> R<u64> {
    let m = resolve_method(t, f, m)?;
    let h = unsafe { *a };
    if h == 0 { return Err(t.npe(&format!("Attempt to invoke virtual method '{}' on a null object reference", interp::pretty(m)))); }
    let site = proto_type(t, f, p)?;
    let a = unsafe { a.add(1) };
    let n = m.name_str();
    if m.class().desc == VH.as_bytes() { invoke_var(t, h, &n, &site, a, false) } else { invoke_handle(t, h, &site, a, n == "invokeExact") }
}

static SITES: Mutex<Option<HashMap<(usize, u32), u32>>> = Mutex::new(None);

pub fn custom(t: &mut Thread, c: Cl, f: &'static DexFile, i: u32, a: *const u32) -> R<u64> {
    let key = (f as *const DexFile as usize, i);
    let known = SITES.lock().unwrap().as_ref().and_then(|m| m.get(&key).copied());
    let g = match known {
        Some(g) => g,
        None => {
            let s = match link(t, c, f, i) { Ok(s) => s, Err(_) => return Err(bootstrap_error(t)) };
            let g = gc::global(s);
            let mut m = SITES.lock().unwrap();
            // два потока связали одно место: остаётся первый
            let first = *m.get_or_insert_default().entry(key).or_insert(g);
            drop(m);
            if first != g { gc::global_free(g); }
            first
        }
    };
    let site = gc::global_get(g);
    let m = jmethod!(t, "Ljava/lang/invoke/CallSite;", "getTarget", "()Ljava/lang/invoke/MethodHandle;");
    let h = t.call_virtual(m, &[site])? as Ref;
    let y = site_type(t, f, i)?;
    invoke_handle(t, h, &y, a, true)
}
fn bootstrap_error(t: &mut Thread) -> Exc {
    let e = t.take_exception();
    let error = find_class(t, 0, b"Ljava/lang/Error;");
    if let Ok(k) = error { if class_of(e).is_subclass(k) { return t.throw_ref(e); } }
    let r = t.string("Exception from call site #0 bootstrap method").and_then(|s| new_with(t, "Ljava/lang/BootstrapMethodError;", "(Ljava/lang/String;Ljava/lang/Throwable;)V", &[s, e]));
    match r { Ok(o) => t.throw_ref(o), Err(e) => e }
}
fn site_values(t: &mut Thread, f: &'static DexFile, i: u32) -> R<Vec<Value>> {
    let r = f.dex.call_site(i).and_then(|at| {
        let mut p = Cur { b: f.dex.bytes(), at: at as usize };
        let mut v = vec![];
        for _ in 0..p.uleb()? { v.push(annot::value(&mut p)?); }
        Ok(v)
    });
    match r { Ok(v) if v.len() >= 3 => Ok(v), _ => Err(t.throw("Ljava/lang/ClassFormatError;", "call site")) }
}
fn site_type(t: &mut Thread, f: &'static DexFile, i: u32) -> R<Type> {
    match site_values(t, f, i)?[2] { Value::Proto(p) => proto_type(t, f, p), _ => Err(t.throw("Ljava/lang/ClassFormatError;", "call site type")) }
}
/// Связать место вызова: спросить у bootstrap-метода CallSite.
fn link(t: &mut Thread, c: Cl, f: &'static DexFile, i: u32) -> R<Ref> {
    let v = site_values(t, f, i)?;
    let Value::Handle(b) = v[0] else { return Err(t.throw("Ljava/lang/ClassFormatError;", "bootstrap method")) };
    let class = |t: &mut Thread, d: &str| find_class(t, 0, d.as_bytes()).map(|c| c as *const Class);
    let mut y = Type { ret: class(t, "Ljava/lang/invoke/CallSite;")?, args: vec![class(t, "Ljava/lang/invoke/MethodHandles$Lookup;")?] };
    for x in &v[1..] {
        let d = match x { Value::String(_) => "Ljava/lang/String;", Value::Proto(_) => MT, Value::Handle(_) => MH, Value::Type(_) => "Ljava/lang/Class;", Value::Int(n) if *n as i32 as i64 == *n => "I", Value::Int(_) => "J", Value::Float(_) => "F", Value::Double(_) => "D", Value::Bool(_) => "Z", _ => "Ljava/lang/Object;" };
        y.args.push(class(t, d)?);
    }
    let h = const_handle(t, c, f, b)?;
    // тип int в файле не отличить от long, который в него влез: спрашиваем у самого метода
    let own = handle_type(t, h)?.1;
    for k in 0..y.args.len().min(own.args.len()) { if matches!(v.get(k.wrapping_sub(1)), Some(Value::Int(_))) && !is_ref(own.arg(k)) { y.args[k] = own.args[k]; } }
    scratch(t, y.words(), |t, p| {
        let look = new_with(t, "Ljava/lang/invoke/MethodHandles$Lookup;", "(Ljava/lang/Class;)V", &[c.mirror()])?;
        store(p, y.arg(0), look as u64);
        let mut q = 1;
        for (k, x) in v[1..].iter().enumerate() {
            let w = match *x {
                Value::String(s) => interp::resolve_string(t, f, s)? as u64,
                Value::Proto(p) => const_type(t, f, p)? as u64,
                Value::Handle(h) => const_handle(t, c, f, h)? as u64,
                Value::Type(i) => resolve_class(t, f, i)?.mirror() as u64,
                Value::Int(n) => n as u64,
                Value::Float(x) => x.to_bits() as u64,
                Value::Double(x) => x.to_bits(),
                Value::Bool(b) => b as u64,
                _ => 0,
            };
            store(unsafe { p.add(q) }, y.arg(k + 1), w);
            q += width(y.arg(k + 1));
        }
        let s = invoke_handle(t, h, &y, p, false)? as Ref;
        if s == 0 { return Err(t.throw("Ljava/lang/ClassCastException;", "Bootstrap method returned null")); }
        Ok(s)
    })
}

pub fn const_type(t: &mut Thread, f: &'static DexFile, i: u32) -> R<Ref> { let y = proto_type(t, f, i)?; make_type(t, &y) }

pub fn const_handle(t: &mut Thread, c: Cl, f: &'static DexFile, i: u32) -> R<Ref> {
    let (kind, id) = match f.dex.method_handle(i) { Ok(x) => x, Err(e) => return Err(t.throw("Ljava/lang/ClassFormatError;", e.0)) };
    let void = find_class(t, 0, b"V")? as *const Class;
    let (p, art, y, varargs) = if kind < 4 {
        let x = resolve_field(t, f, id)?;
        let v = resolve_class(t, f, f.dex.field(id).unwrap().kind as u32)? as *const Class;
        let (art, ret, mut args) = match kind { 0 => (SPUT, void, vec![]), 1 => (SGET, v, vec![]), 2 => (IPUT, void, vec![x.class]), _ => (IGET, v, vec![x.class]) };
        if ret == void { args.push(v); }
        (x as *const Field as u64, art, Type { ret, args }, false)
    } else {
        let m = resolve_method(t, f, id)?;
        let d = f.dex.method(id).unwrap();
        let owner = resolve_class(t, f, d.class as u32)?;
        let mut y = proto_type(t, f, d.kind as u32)?;
        if kind == 6 {
            let look = new_with(t, "Ljava/lang/invoke/MethodHandles$Lookup;", "(Ljava/lang/Class;)V", &[c.mirror()])?;
            let y = make_type(t, &y)?;
            let m = jmethod!(t, "Ljava/lang/invoke/MethodHandles$Lookup;", "findConstructor", "(Ljava/lang/Class;Ljava/lang/invoke/MethodType;)Ljava/lang/invoke/MethodHandle;");
            return Ok(t.call(m, &[look, owner.mirror(), y])? as Ref);
        }
        if kind != 4 { y.args.insert(0, owner); }
        // invoke-direct на чужой метод — это super
        let art = match kind { 4 => STATIC, 5 => 0, 7 => if std::ptr::eq(m.class(), c) { DIRECT } else { y.args[0] = c; SUPER }, _ => 4 };
        (m as *const Method as u64, art, y, m.access & 0x80 != 0)
    };
    let last = y.args.last().copied();
    let ty = make_type(t, &y)?;
    let w = two(p as i64);
    let h = new_with(t, "Ljava/lang/invoke/MethodHandleImpl;", "(JILjava/lang/invoke/MethodType;)V", &[w[0], w[1], art, ty])?;
    if !varargs { return Ok(h); }
    let last = unsafe { &*last.unwrap() }.mirror();
    let m = jmethod!(t, MH, "asVarargsCollector", "(Ljava/lang/Class;)Ljava/lang/invoke/MethodHandle;");
    Ok(t.call_virtual(m, &[h, last])? as Ref)
}

/// Вызов через отражение запрещён: у него нет типов места вызова.
fn reflective(t: &mut Thread, what: &str) -> R<u64> { Err(t.throw("Ljava/lang/UnsupportedOperationException;", &format!("{what} cannot be invoked reflectively."))) }
macro_rules! no_reflection {
    ($($n:literal $r:literal),*) => { &[
        $((concat!("Ljava/lang/invoke/VarHandle;->", $n, "([Ljava/lang/Object;)", $r), { let n: Native = |t, _| reflective(t, concat!("VarHandle.", $n)); n }),)*
        ("Ljava/lang/invoke/MethodHandle;->invoke([Ljava/lang/Object;)Ljava/lang/Object;", |t, _| reflective(t, "MethodHandle.invoke")),
        ("Ljava/lang/invoke/MethodHandle;->invokeExact([Ljava/lang/Object;)Ljava/lang/Object;", |t, _| reflective(t, "MethodHandle.invokeExact")),
        ("Ljava/lang/invoke/MethodHandleImpl;->getMemberInternal()Ljava/lang/reflect/Member;", |t, a| {
            let h = a.r(0);
            let p: u64 = heap::get(h, joff!(t, MH, "artFieldOrMethod", "J"));
            let kind: u32 = heap::get(h, joff!(t, MH, "handleKind", "I"));
            Ok(if kind >= IGET { new_field(t, unsafe { &*(p as *const Field) })? } else { new_method(t, unsafe { &*(p as *const Method) })? } as u64)
        }),
    ] };
}
pub static TABLE: &[(&str, Native)] = no_reflection!("get" "Ljava/lang/Object;", "set" "V", "getVolatile" "Ljava/lang/Object;", "setVolatile" "V", "getOpaque" "Ljava/lang/Object;", "setOpaque" "V", "getAcquire" "Ljava/lang/Object;", "setRelease" "V",
    "compareAndSet" "Z", "compareAndExchange" "Ljava/lang/Object;", "compareAndExchangeAcquire" "Ljava/lang/Object;", "compareAndExchangeRelease" "Ljava/lang/Object;", "weakCompareAndSetPlain" "Z", "weakCompareAndSet" "Z", "weakCompareAndSetAcquire" "Z", "weakCompareAndSetRelease" "Z",
    "getAndSet" "Ljava/lang/Object;", "getAndSetAcquire" "Ljava/lang/Object;", "getAndSetRelease" "Ljava/lang/Object;", "getAndAdd" "Ljava/lang/Object;", "getAndAddAcquire" "Ljava/lang/Object;", "getAndAddRelease" "Ljava/lang/Object;",
    "getAndBitwiseOr" "Ljava/lang/Object;", "getAndBitwiseOrRelease" "Ljava/lang/Object;", "getAndBitwiseOrAcquire" "Ljava/lang/Object;", "getAndBitwiseAnd" "Ljava/lang/Object;", "getAndBitwiseAndRelease" "Ljava/lang/Object;", "getAndBitwiseAndAcquire" "Ljava/lang/Object;",
    "getAndBitwiseXor" "Ljava/lang/Object;", "getAndBitwiseXorRelease" "Ljava/lang/Object;", "getAndBitwiseXorAcquire" "Ljava/lang/Object;");
