//! Отражение: java.lang.Class, поля, методы, аннотации, прокси, загрузка DEX из Java.
use super::*;
use crate::{annot::{self, Annotation, Tagged, Value}, dex::{Cur, NO_INDEX}, heap, interp, jmethod, joff};
use lang::{descriptor, nop, real_loader};
use std::sync::atomic::AtomicPtr;

// ---- объекты отражения ----

pub fn new_field(t: &mut Thread, f: &'static Field) -> R<Ref> {
    let c = f.class();
    let ty = find_class(t, c.loader(), f.desc)?;
    let k = find_class(t, 0, b"Ljava/lang/reflect/Field;")?;
    interp::init_class(t, k)?;
    let o = t.new_object(k)?;
    heap::put(o, joff!(t, "Ljava/lang/reflect/Field;", "accessFlags", "I"), f.access);
    heap::put(o, joff!(t, "Ljava/lang/reflect/Field;", "declaringClass", "Ljava/lang/Class;"), c.mirror());
    heap::put(o, joff!(t, "Ljava/lang/reflect/Field;", "type", "Ljava/lang/Class;"), ty.mirror());
    heap::put(o, joff!(t, "Ljava/lang/reflect/Field;", "offset", "I"), f.off() as u32);
    // номер в списке полей класса: по нему объект возвращается к полю
    heap::put(o, joff!(t, "Ljava/lang/reflect/Field;", "artFieldIndex", "I"), (f as *const Field as usize - c.fields.as_ptr() as usize) as u32 / std::mem::size_of::<Field>() as u32);
    Ok(o)
}
pub fn field_of(t: &mut Thread, o: Ref) -> R<&'static Field> {
    let c = of_mirror(heap::get(o, joff!(t, "Ljava/lang/reflect/Field;", "declaringClass", "Ljava/lang/Class;")));
    Ok(&c.fields[heap::get::<u32>(o, joff!(t, "Ljava/lang/reflect/Field;", "artFieldIndex", "I")) as usize])
}

pub fn new_method(t: &mut Thread, m: &'static Method) -> R<Ref> {
    let k = find_class(t, 0, if m.is_ctor() { b"Ljava/lang/reflect/Constructor;" } else { b"Ljava/lang/reflect/Method;" })?;
    interp::init_class(t, k)?;
    let o = t.new_object(k)?;
    heap::put(o, joff!(t, "Ljava/lang/reflect/Executable;", "accessFlags", "I"), m.access);
    heap::put(o, joff!(t, "Ljava/lang/reflect/Executable;", "artMethod", "J"), m as *const Method as u64);
    heap::put(o, joff!(t, "Ljava/lang/reflect/Executable;", "declaringClass", "Ljava/lang/Class;"), m.class().mirror());
    heap::put(o, joff!(t, "Ljava/lang/reflect/Executable;", "declaringClassOfOverriddenMethod", "Ljava/lang/Class;"), m.class().mirror());
    heap::put(o, joff!(t, "Ljava/lang/reflect/Executable;", "dexMethodIndex", "I"), m.id);
    Ok(o)
}
pub fn method_of(t: &mut Thread, o: Ref) -> R<&'static Method> { Ok(unsafe { &*(heap::get::<u64>(o, joff!(t, "Ljava/lang/reflect/Executable;", "artMethod", "J")) as *const Method) }) }

fn list(t: &mut Thread, elem: &str, v: &[Ref]) -> R<Ref> {
    let a = t.array_of(elem, v.len())?;
    array_mut::<Ref>(a).copy_from_slice(v);
    Ok(a)
}
/// Массив, который заполняется по одному: пока он в работе, сборщик видит уже созданное.
fn fill<T: Copy>(t: &mut Thread, elem: &str, v: &[T], mut f: impl FnMut(&mut Thread, T) -> R<Ref>) -> R<Ref> {
    let a = t.array_of(elem, v.len())?;
    for (i, &x) in v.iter().enumerate() { let o = f(t, x)?; array_mut::<Ref>(a)[i] = o; }
    Ok(a)
}

pub fn param_types(t: &mut Thread, m: &'static Method) -> R<Vec<&'static Class>> {
    let l = m.class().loader();
    let mut v = vec![];
    for d in interp::params(sym_name(m.sig)) { v.push(find_class(t, l, d)?); }
    Ok(v)
}
pub fn return_type(t: &mut Thread, m: &'static Method) -> R<&'static Class> {
    let s = sym_name(m.sig);
    find_class(t, m.class().loader(), &s[s.iter().position(|&c| c == b')').unwrap() + 1..])
}
fn class_array(t: &mut Thread, v: &[&'static Class]) -> R<Ref> { let r: Vec<Ref> = v.iter().map(|c| c.mirror()).collect(); list(t, "Ljava/lang/Class;", &r) }

/// `(…)` по массиву классов — начало сигнатуры, без типа результата.
fn sig_prefix(params: Ref) -> Option<Vec<u8>> {
    let mut s = vec![b'('];
    if params != 0 { for &c in array::<Ref>(params) { if c == 0 { return None; } s.extend(of_mirror(c).desc); } }
    s.push(b')');
    Some(s)
}

fn declared_method(t: &mut Thread, c: &'static Class, name: Ref, params: Ref) -> R<Ref> {
    if name == 0 { return Err(t.npe("name == null")); }
    let (n, Some(p)) = (text(name), sig_prefix(params)) else { return Ok(0) };
    let mut best: Option<&'static Method> = None;
    for m in &c.methods {
        if m.access & ACC_CONSTRUCTOR != 0 || sym_name(m.name) != n.as_bytes() || !sym_name(m.sig).starts_with(&p) { continue; }
        // из мостовых и настоящих берётся настоящий
        if best.is_none_or(|b| b.access & 0x1040 != 0 && m.access & 0x1040 == 0) { best = Some(m); }
    }
    match best { Some(m) => new_method(t, m), None => Ok(0) }
}

// ---- упаковка примитивов ----

pub fn boxed(t: &mut Thread, d: u8, v: u64) -> R<Ref> {
    let (c, s) = match d {
        b'Z' => ("Ljava/lang/Boolean;", "(Z)Ljava/lang/Boolean;"), b'B' => ("Ljava/lang/Byte;", "(B)Ljava/lang/Byte;"), b'C' => ("Ljava/lang/Character;", "(C)Ljava/lang/Character;"), b'S' => ("Ljava/lang/Short;", "(S)Ljava/lang/Short;"),
        b'I' => ("Ljava/lang/Integer;", "(I)Ljava/lang/Integer;"), b'F' => ("Ljava/lang/Float;", "(F)Ljava/lang/Float;"), b'J' => ("Ljava/lang/Long;", "(J)Ljava/lang/Long;"), b'D' => ("Ljava/lang/Double;", "(D)Ljava/lang/Double;"),
        b'V' => return Ok(0),
        _ => return Ok(v as Ref),
    };
    let c = find_class(t, 0, c.as_bytes())?;
    interp::init_class(t, c)?;
    let a = two(v as i64);
    Ok(t.call(c.method("valueOf", s), if matches!(d, b'J' | b'D') { &a } else { &a[..1] })? as Ref)
}
/// Буква примитива, если это его обёртка.
pub fn unboxed_kind(o: Ref) -> Option<u8> {
    Some(match class_of(o).desc {
        b"Ljava/lang/Boolean;" => b'Z', b"Ljava/lang/Byte;" => b'B', b"Ljava/lang/Character;" => b'C', b"Ljava/lang/Short;" => b'S', b"Ljava/lang/Integer;" => b'I', b"Ljava/lang/Float;" => b'F', b"Ljava/lang/Long;" => b'J', b"Ljava/lang/Double;" => b'D',
        _ => return None,
    })
}
pub fn unboxed(o: Ref, k: u8) -> u64 {
    let c = class_of(o);
    interp::get_raw(o, c.field("value", unsafe { std::str::from_utf8_unchecked(&[k]) }).off(), k)
}
/// Расширение примитива по правилам Java; `None` — нельзя.
pub fn widen(from: u8, to: u8, v: u64) -> Option<u64> {
    if from == to { return Some(v); }
    let i = v as u32 as i32;
    Some(match (from, to) {
        (b'B', b'S' | b'I') | (b'S', b'I') | (b'C', b'I') => v,
        (b'B' | b'S' | b'C' | b'I', b'J') => i as i64 as u64,
        (b'B' | b'S' | b'C' | b'I', b'F') => (i as f32).to_bits() as u64,
        (b'B' | b'S' | b'C' | b'I', b'D') => (i as f64).to_bits(),
        (b'J', b'F') => (v as i64 as f32).to_bits() as u64,
        (b'J', b'D') => (v as i64 as f64).to_bits(),
        (b'F', b'D') => (f32::from_bits(v as u32) as f64).to_bits(),
        _ => return None,
    })
}
fn narrowing(t: &mut Thread, from: u8, to: u8) -> Exc { iae(t, &format!("Invalid primitive conversion from {} to {}", type_name(&[from]), type_name(&[to]))) }
fn iae(t: &mut Thread, s: &str) -> Exc { t.throw("Ljava/lang/IllegalArgumentException;", s) }

/// Аргументы из Object[] — в слова.
fn unpack(t: &mut Thread, m: &'static Method, args: Ref, out: &mut Vec<u32>) -> R<()> {
    let types = param_types(t, m)?;
    let n = if args == 0 { 0 } else { array_len(args) };
    if n != types.len() { return Err(iae(t, &format!("Wrong number of arguments; expected {}, got {n}", types.len()))); }
    for (i, c) in types.iter().enumerate() {
        let o = array::<Ref>(args)[i];
        if c.prim == 0 {
            if o != 0 && !class_of(o).assignable(c) { return Err(iae(t, &format!("method {} argument {} has type {}, got {}", format!("{}.{}", m.class().java_name(), m.name_str()), i + 1, c.java_name(), class_of(o).java_name()))); }
            out.push(o);
        } else {
            let v = if o == 0 { None } else { unboxed_kind(o).and_then(|k| widen(k, c.prim, unboxed(o, k))) };
            let Some(v) = v else { return Err(iae(t, &format!("method {} argument {} has type {}, got {}", format!("{}.{}", m.class().java_name(), m.name_str()), i + 1, c.java_name(), if o == 0 { "null".into() } else { class_of(o).java_name() }))) };
            out.push(v as u32);
            if matches!(c.prim, b'J' | b'D') { out.push((v >> 32) as u32); }
        }
    }
    Ok(())
}
fn wrap_ite(t: &mut Thread) -> Exc {
    let e = t.take_exception();
    match new_with(t, "Ljava/lang/reflect/InvocationTargetException;", "(Ljava/lang/Throwable;)V", &[e]) { Ok(x) => t.throw_ref(x), Err(e) => e }
}
/// Проверка доступа: `setAccessible` снимает её. Кадр 0 — сам нативный метод, вызывающий — кадр 1.
fn check_access(t: &mut Thread, o: Ref, c: &'static Class, access: u32, what: impl Fn() -> String) -> R<()> {
    if heap::get::<u8>(o, joff!(t, "Ljava/lang/reflect/AccessibleObject;", "override", "Z")) != 0 { return Ok(()); }
    if access & ACC_PUBLIC != 0 && c.access & ACC_PUBLIC != 0 { return Ok(()); }
    let who = unsafe { t.frame.as_ref().and_then(|f| f.prev.as_ref()).map(|f| f.method.class()) };
    let Some(w) = who else { return Ok(()) };
    if std::ptr::eq(w, c) || w.loader() == 0 || (access & ACC_PRIVATE == 0 && w.loader() == c.loader() && w.package() == c.package()) || (access & (ACC_PROTECTED | ACC_PUBLIC) != 0 && w.is_subclass(c)) { return Ok(()); }
    if access & ACC_PUBLIC != 0 && c.access & ACC_PUBLIC != 0 { return Ok(()); }
    let m = format!("Class {} cannot access {} {} of class {}", w.java_name(), modifiers(access), what(), c.java_name());
    Err(t.throw("Ljava/lang/IllegalAccessException;", &m))
}
fn modifiers(a: u32) -> &'static str { if a & ACC_PRIVATE != 0 { "private " } else if a & ACC_PROTECTED != 0 { "protected " } else if a & ACC_PUBLIC != 0 { "public " } else { "" } }

fn invoke(t: &mut Thread, a: A) -> R<u64> {
    let (mo, this, args) = (a.r(0), a.r(1), a.r(2));
    let mut m = method_of(t, mo)?;
    let c = m.class();
    if m.is_static() { interp::init_class(t, c)?; }
    let mut v = vec![];
    if !m.is_static() {
        if this == 0 { return Err(t.npe("null receiver")); }
        if !class_of(this).assignable(c) { return Err(iae(t, &format!("Expected receiver of type {}, but got {}", c.java_name(), class_of(this).java_name()))); }
        v.push(this);
    }
    check_access(t, mo, c, m.access, || format!("method {}", interp::pretty(m)))?;
    unpack(t, m, args, &mut v)?;
    if !m.is_static() { m = interp::select(t, class_of(this), m)?; }
    match t.call(m, &v) { Ok(r) => Ok(boxed(t, m.shorty[0], r)? as u64), Err(_) => Err(wrap_ite(t)) }
}

fn construct(t: &mut Thread, a: A) -> R<u64> {
    let m = method_of(t, a.r(0))?;
    let c = m.class();
    if c.access & (ACC_ABSTRACT | ACC_INTERFACE) != 0 { return Err(t.throw("Ljava/lang/InstantiationException;", &format!("Can't instantiate abstract class {}", c.java_name()))); }
    check_access(t, a.r(0), c, m.access, || format!("constructor {}", interp::pretty(m)))?;
    interp::init_class(t, c)?;
    if std::ptr::eq(c, known().string) {
        let mut v = vec![];
        unpack(t, m, a.r(1), &mut v)?;
        let f = interp::string_ctor(t, m)?;
        return match t.call(f, &v) { Ok(r) => Ok(r), Err(_) => Err(wrap_ite(t)) };
    }
    let o = t.new_object(c)?;
    let mut v = vec![o];
    unpack(t, m, a.r(1), &mut v)?;
    match t.call(m, &v) { Ok(_) => Ok(o as u64), Err(_) => Err(wrap_ite(t)) }
}

// ---- поля ----

/// Поле и объект, в котором оно лежит.
fn place(t: &mut Thread, a: A, write: bool) -> R<(&'static Field, Ref)> {
    let f = field_of(t, a.r(0))?;
    let c = f.class();
    let o = if f.is_static() { interp::init_class(t, c)?; c.mirror() } else {
        let o = a.r(1);
        if o == 0 { return Err(t.npe("null receiver")); }
        if !class_of(o).assignable(c) { return Err(iae(t, &format!("Expected receiver of type {}, but got {}", c.java_name(), class_of(o).java_name()))); }
        o
    };
    check_access(t, a.r(0), c, f.access, || format!("field {} {}.{}", java_name(f.desc), c.java_name(), String::from_utf8_lossy(sym_name(f.name))))?;
    if write && f.access & ACC_FINAL != 0 && (f.is_static() || heap::get::<u8>(a.r(0), joff!(t, "Ljava/lang/reflect/AccessibleObject;", "override", "Z")) == 0) {
        return Err(t.throw("Ljava/lang/IllegalAccessException;", &format!("Cannot set {} field {} of class {}", if f.is_static() { "static final" } else { "final" }, String::from_utf8_lossy(sym_name(f.name)), c.java_name())));
    }
    Ok((f, o))
}
fn get_prim(t: &mut Thread, a: A, to: u8) -> R<u64> {
    let (f, o) = place(t, a, false)?;
    let k = f.desc[0];
    match if f.is_ref() { None } else { widen(k, to, interp::get_raw(o, f.off(), k)) } { Some(v) => Ok(v), None if f.is_ref() => Err(iae(t, &format!("Not a primitive field: {}.{}", f.class().java_name(), String::from_utf8_lossy(sym_name(f.name))))), None => Err(narrowing(t, k, to)) }
}
fn set_prim(t: &mut Thread, a: A, from: u8, v: u64) -> R<u64> {
    let (f, o) = place(t, a, true)?;
    match if f.is_ref() { None } else { widen(from, f.desc[0], v) } { Some(v) => { interp::put_raw(o, f.off(), f.desc[0], v); Ok(0) } None if f.is_ref() => Err(iae(t, &format!("Not a primitive field: {}.{}", f.class().java_name(), String::from_utf8_lossy(sym_name(f.name))))), None => Err(narrowing(t, from, f.desc[0])) }
}

// ---- аннотации ----

struct Annots { class: u32, fields: Vec<(u32, u32)>, methods: Vec<(u32, u32)>, params: Vec<(u32, u32)> }
fn directory(c: &Class) -> Option<(&'static DexFile, Annots)> {
    let f = c.dex?;
    let off = c.def?.annotations_off as usize;
    if off == 0 { return None; }
    let g = |i: usize| f.dex.bytes().get(off + i * 4..off + i * 4 + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()));
    let (nf, nm, np) = (g(1)? as usize, g(2)? as usize, g(3)? as usize);
    let part = |from: usize, n: usize| (0..n).filter_map(|i| Some((g(from + i * 2)?, g(from + i * 2 + 1)?))).collect::<Vec<_>>();
    Some((f, Annots { class: g(0)?, fields: part(4, nf), methods: part(4 + nf * 2, nm), params: part(4 + (nf + nm) * 2, np) }))
}
/// Аннотации набора вместе с видимостью (0 — build, 1 — runtime, 2 — system).
fn set(f: &DexFile, off: u32) -> Vec<(u8, Annotation)> {
    if off == 0 { return vec![]; }
    let b = f.dex.bytes();
    let u = |o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap());
    let off = off as usize;
    (0..u(off) as usize).filter_map(|i| {
        let mut p = Cur { b, at: u(off + 4 + i * 4) as usize };
        Some((p.u8().ok()?, annot::annotation(&mut p).ok()?))
    }).collect()
}
fn class_set(c: &Class) -> Vec<(u8, Annotation)> { directory(c).map_or(vec![], |(f, a)| set(f, a.class)) }
fn pick(v: &[(u32, u32)], id: u32) -> u32 { v.iter().find(|x| x.0 == id).map_or(0, |x| x.1) }
fn method_set(m: &Method) -> Vec<(u8, Annotation)> { directory(m.class()).map_or(vec![], |(f, a)| set(f, pick(&a.methods, m.id))) }
fn field_set(x: &Field) -> Vec<(u8, Annotation)> { directory(x.class()).map_or(vec![], |(f, a)| set(f, pick(&a.fields, x.id))) }

/// Значение системной аннотации (`Ldalvik/annotation/…;`).
fn system(f: &DexFile, v: &[(u8, Annotation)], ty: &str, elem: &str) -> Option<Value> {
    let a = v.iter().find(|(k, a)| *k == 2 && f.dex.type_name(a.ty).ok() == Some(ty.as_bytes()))?;
    a.1.elems.iter().find(|(n, _)| f.dex.string(*n).is_ok_and(|s| s.0 == elem.as_bytes())).map(|(_, v)| v.1.clone())
}

fn make_value(t: &mut Thread, f: &'static DexFile, v: &Tagged, ty: &'static Class) -> R<Ref> {
    let k = match v.0 { 0 => b'B', 2 => b'S', 3 => b'C', 4 => b'I', 6 => b'J', 0x10 => b'F', 0x11 => b'D', 0x1f => b'Z', _ => 0 };
    if k != 0 { return boxed(t, k, raw_value(&v.1)); }
    Ok(match &v.1 {
        Value::String(i) => interp::resolve_string(t, f, *i)?,
        Value::Type(i) => resolve_class(t, f, *i)?.mirror(),
        Value::Enum(i) | Value::Field(i) => { let x = resolve_field(t, f, *i)?; interp::init_class(t, x.class())?; heap::get(x.class().mirror(), x.off()) }
        Value::Method(i) => { let m = resolve_method(t, f, *i)?; new_method(t, m)? }
        Value::Annotation(a) => make_annotation(t, f, a)?,
        Value::Array(items) => {
            let Some(e) = ty.elem else { return Ok(0) };
            let a = t.new_array(ty, items.len() as i32)?;
            for (i, x) in items.iter().enumerate() {
                if e.prim != 0 { interp::put_raw(a, ARRAY_DATA + (i << ty.shift), e.prim, raw_value(&x.1)); }
                else { let o = make_value(t, f, x, e)?; array_mut::<Ref>(a)[i] = o; }
            }
            a
        }
        _ => 0,
    })
}
fn raw_value(v: &Value) -> u64 { match v { Value::Int(v) => *v as u64, Value::Bool(b) => *b as u64, Value::Float(x) => x.to_bits() as u64, Value::Double(x) => x.to_bits(), _ => 0 } }

fn make_annotation(t: &mut Thread, f: &'static DexFile, a: &Annotation) -> R<Ref> {
    let c = resolve_class(t, f, a.ty)?;
    let ms = t.array_of("Llibcore/reflect/AnnotationMember;", a.elems.len())?;
    for (i, (n, v)) in a.elems.iter().enumerate() {
        let name = interp::resolve_string(t, f, *n)?;
        let n = text(name);
        let Some(m) = c.methods.iter().find(|m| sym_name(m.name) == n.as_bytes() && m.ins == 1) else { continue };
        let ty = return_type(t, m)?;
        let v = make_value(t, f, v, ty)?;
        let mo = new_method(t, m)?;
        let o = new_with(t, "Llibcore/reflect/AnnotationMember;", "(Ljava/lang/String;Ljava/lang/Object;Ljava/lang/Class;Ljava/lang/reflect/Method;)V", &[name, v, ty.mirror(), mo])?;
        array_mut::<Ref>(ms)[i] = o;
    }
    let m = jmethod!(t, "Llibcore/reflect/AnnotationFactory;", "createAnnotation", "(Ljava/lang/Class;[Llibcore/reflect/AnnotationMember;)Ljava/lang/annotation/Annotation;");
    Ok(t.call(m, &[c.mirror(), ms])? as Ref)
}
/// Видимые программе аннотации. Тех, чьих классов нет, Android молча не показывает.
fn runtime_annotations(t: &mut Thread, f: Option<&'static DexFile>, v: Vec<(u8, Annotation)>) -> R<Ref> {
    let Some(f) = f else { return t.array_of("Ljava/lang/annotation/Annotation;", 0) };
    let mut keep = vec![];
    for (k, a) in v { if k == 1 { match resolve_class(t, f, a.ty) { Ok(_) => keep.push(a), Err(_) => t.exception = 0 } } }
    let out = t.array_of("Ljava/lang/annotation/Annotation;", keep.len())?;
    for (i, a) in keep.iter().enumerate() { let o = make_annotation(t, f, a)?; array_mut::<Ref>(out)[i] = o; }
    Ok(out)
}
fn one_annotation(t: &mut Thread, f: Option<&'static DexFile>, v: Vec<(u8, Annotation)>, want: Ref) -> R<Ref> {
    let Some(f) = f else { return Ok(0) };
    if want == 0 { return Err(t.npe("annotationClass == null")); }
    let w = of_mirror(want);
    for (k, a) in v {
        if k != 1 || f.dex.type_name(a.ty).ok() != Some(w.desc) { continue; }
        match resolve_class(t, f, a.ty) { Ok(c) if std::ptr::eq(c, w) => return make_annotation(t, f, &a), Ok(_) => {} Err(_) => t.exception = 0 }
    }
    Ok(0)
}
fn has(f: Option<&'static DexFile>, v: &[(u8, Annotation)], want: Ref) -> bool { f.is_some_and(|f| want != 0 && v.iter().any(|(k, a)| *k == 1 && f.dex.type_name(a.ty).ok() == Some(of_mirror(want).desc))) }

fn signature(t: &mut Thread, f: Option<&'static DexFile>, v: &[(u8, Annotation)]) -> R<u64> {
    let Some(f) = f else { return Ok(0) };
    let Some(Value::Array(p)) = system(f, v, "Ldalvik/annotation/Signature;", "value") else { return Ok(0) };
    let ids: Vec<u32> = p.iter().filter_map(|x| if let Value::String(i) = x.1 { Some(i) } else { None }).collect();
    Ok(fill(t, "Ljava/lang/String;", &ids, |t, i| interp::resolve_string(t, f, i))? as u64)
}
fn thrown(t: &mut Thread, m: &'static Method) -> R<Ref> {
    if m.class().access & ACC_PROXY != 0 { return class_array(t, &[]); }
    let f = m.class().dex;
    let v = f.and_then(|f| system(f, &method_set(m), "Ldalvik/annotation/Throws;", "value"));
    let mut out = vec![];
    if let (Some(f), Some(Value::Array(p))) = (f, v) { for x in p { if let Value::Type(i) = x.1 { out.push(resolve_class(t, f, i)?); } } }
    class_array(t, &out)
}

/// Внешний класс: из EnclosingClass или класс метода из EnclosingMethod.
fn enclosing(t: &mut Thread, c: &'static Class) -> R<Option<&'static Class>> {
    let Some(f) = c.dex else { return Ok(None) };
    let v = class_set(c);
    if let Some(Value::Type(i)) = system(f, &v, "Ldalvik/annotation/EnclosingClass;", "value") { return resolve_class(t, f, i).map(Some); }
    if let Some(Value::Method(i)) = system(f, &v, "Ldalvik/annotation/EnclosingMethod;", "value") { return resolve_method(t, f, i).map(|m| Some(m.class())); }
    Ok(None)
}
fn enclosing_method(t: &mut Thread, c: &'static Class, ctor: bool) -> R<u64> {
    let Some(f) = c.dex else { return Ok(0) };
    match system(f, &class_set(c), "Ldalvik/annotation/EnclosingMethod;", "value") {
        Some(Value::Method(i)) => { let m = resolve_method(t, f, i)?; if m.is_ctor() == ctor { Ok(new_method(t, m)? as u64) } else { Ok(0) } }
        _ => Ok(0),
    }
}

// ---- прокси ----

fn generate_proxy(t: &mut Thread, a: A) -> R<u64> {
    let (name, ifs, loader, methods, throws) = (text(a.r(0)), a.r(1), a.r(2), a.r(3), a.r(4));
    let sup = find_class(t, 0, b"Ljava/lang/reflect/Proxy;")?;
    let ctor = sup.method("<init>", "(Ljava/lang/reflect/InvocationHandler;)V");
    let interfaces: Vec<&'static Class> = array::<Ref>(ifs).iter().map(|&m| of_mirror(m)).collect();
    let mut from = vec![];
    for i in 0..array_len(methods) { from.push(method_of(t, array::<Ref>(methods)[i])?); }
    let c = define_proxy(t, descriptor(&name), sup, interfaces, real_loader(loader), |me| {
        let base = |m: &Method, access: u32| Method {
            class: me, name: m.name, sig: m.sig, shorty: m.shorty, access, id: m.id, vindex: NO_INDEX, code_off: 0, registers: m.ins, ins: m.ins, tries: 0, insns: std::ptr::null(), insns_len: 0,
            native: AtomicPtr::new(std::ptr::null_mut()), proxy_of: AtomicPtr::new(m as *const _ as *mut _), jit: AtomicPtr::new(std::ptr::null_mut()), fast: std::sync::atomic::AtomicU64::new(crate::jit::stub()), hot: Default::default(), late: Default::default(),
        };
        let mut v = vec![base(ctor, ACC_PUBLIC | ACC_CONSTRUCTOR)];
        for m in &from { v.push(base(m, ACC_PUBLIC | ACC_FINAL)); }
        (vec![], v)
    })?;
    // список исключений держим на классе: понадобится при вызове
    THROWS.lock().unwrap().push((c as *const Class as usize, crate::gc::global(throws)));
    Ok(c.mirror() as u64)
}
static THROWS: std::sync::Mutex<Vec<(usize, u32)>> = std::sync::Mutex::new(Vec::new());

pub fn proxy_call(t: &mut Thread, m: &'static Method, args: *const u32) -> R<u64> {
    let of = unsafe { &*m.proxy_of.load(Acquire) };
    let a = A(args);
    if m.is_ctor() { return t.call(of, &[a.r(0), a.r(1)]); }
    let n = m.shorty.len() - 1;
    let arr = if n == 0 { 0 } else { t.array_of("Ljava/lang/Object;", n)? };
    let mut at = 1;
    for i in 0..n {
        let k = m.shorty[i + 1];
        let wide = matches!(k, b'J' | b'D');
        let o = boxed(t, k, if wide { a.j(at) as u64 } else { a.r(at) as u64 })?;
        array_mut::<Ref>(arr)[i] = o;
        at += 1 + wide as usize;
    }
    let mo = new_method(t, of)?;
    let call = jmethod!(t, "Ljava/lang/reflect/Proxy;", "invoke", "(Ljava/lang/reflect/Proxy;Ljava/lang/reflect/Method;[Ljava/lang/Object;)Ljava/lang/Object;");
    match t.call(call, &[a.r(0), mo, arr]) {
        Ok(r) => {
            let (r, k) = (r as Ref, m.shorty[0]);
            if k == b'V' { return Ok(0); }
            let want = return_type(t, of)?;
            if k == b'L' {
                if r != 0 && !class_of(r).assignable(want) { return Err(t.throw("Ljava/lang/IllegalArgumentException;", &format!("result has type {}, got {}", want.java_name(), class_of(r).java_name()))); }
                return Ok(r as u64);
            }
            if r == 0 { return Err(t.npe(&format!("Expected to unbox a '{}' primitive type but was returned null", want.java_name()))); }
            match unboxed_kind(r).and_then(|x| widen(x, k, unboxed(r, x))) { Some(v) => Ok(v), None => Err(t.throw("Ljava/lang/IllegalArgumentException;", &format!("result has type {}, got {}", want.java_name(), class_of(r).java_name()))) }
        }
        Err(e) => {
            // не объявленное проверяемое исключение — UndeclaredThrowableException
            let x = t.take_exception();
            let k = class_of(x);
            let free = k.is_subclass(find_class(t, 0, b"Ljava/lang/RuntimeException;")?) || k.is_subclass(find_class(t, 0, b"Ljava/lang/Error;")?);
            let list = THROWS.lock().unwrap().iter().find(|p| p.0 == m.class as usize).map(|p| p.1);
            let i = (m as *const Method as usize - m.class().methods.as_ptr() as usize) / std::mem::size_of::<Method>() - 1;
            let declared = list.is_some_and(|g| { let l = crate::gc::global_get(g); l != 0 && array::<Ref>(l).get(i).is_some_and(|&l| l != 0 && array::<Ref>(l).iter().any(|&c| k.assignable(of_mirror(c)))) });
            if free || declared { t.exception = x; return Err(e); }
            let o = new_with(t, "Ljava/lang/reflect/UndeclaredThrowableException;", "(Ljava/lang/Throwable;)V", &[x])?;
            Err(t.throw_ref(o))
        }
    }
}

// ---- DexFile ----

/// Открытые файлы: long[] {0, указатели на DexFile…}. Первое число в Android — файл OAT, его у нас нет.
fn cookie(t: &mut Thread, v: &[&'static DexFile]) -> R<Ref> {
    let a = t.array_of("J", v.len() + 1)?;
    for (i, f) in v.iter().enumerate() { array_mut::<u64>(a)[i + 1] = *f as *const DexFile as u64; }
    Ok(a)
}
fn files(cookie: Ref) -> Vec<&'static DexFile> { if cookie == 0 { vec![] } else { array::<u64>(cookie)[1..].iter().map(|&p| unsafe { &*(p as *const DexFile) }).collect() } }

fn class_for_name(t: &mut Thread, a: A) -> R<u64> {
    let (n, init, loader) = (a.r(0), a.b(1), real_loader(a.r(2)));
    if n == 0 { return Err(t.npe("className == null")); }
    let name = text(n);
    let r = if name.is_empty() || name.contains('/') || (name.starts_with('[') && !valid_array(&name)) { None } else { Some(find_raw(t, loader, &descriptor(&name))) };
    match r {
        Some(Ok(c)) => { if init { interp::init_class(t, c)?; } Ok(c.mirror() as u64) }
        x => {
            let cause = if x.is_some() { t.take_exception() } else { 0 };
            // прочие ошибки (например, ошибка в загрузчике) не заменяются
            if cause != 0 && !matches!(class_of(cause).desc, b"Ljava/lang/ClassNotFoundException;" | b"Ljava/lang/NoClassDefFoundError;") { return Err(t.throw_ref(cause)); }
            // Class.forName превращает причину LinkageError в саму ошибку: у загрузчика системы (не null) причина другая
            let cause = if loader == 0 && a.r(2) != 0 { 0 } else { cause };
            let msg = if x.is_some() { t.string(&name)? } else { t.string(&format!("Invalid name: {name}"))? };
            let e = new_with(t, "Ljava/lang/ClassNotFoundException;", "(Ljava/lang/String;Ljava/lang/Throwable;)V", &[msg, cause])?;
            Err(t.throw_ref(e))
        }
    }
}
fn valid_array(n: &str) -> bool {
    let e = n.trim_start_matches('[');
    (e.len() == 1 && "ZBCSIJFD".contains(e)) || (e.starts_with('L') && e.ends_with(';') && e.len() > 2)
}

fn new_instance(t: &mut Thread, a: A) -> R<u64> {
    let c = of_mirror(a.r(0));
    if c.access & (ACC_ABSTRACT | ACC_INTERFACE) != 0 || c.is_array() || c.prim != 0 {
        return Err(t.throw("Ljava/lang/InstantiationException;", &format!("{} cannot be instantiated", interp_class(c))));
    }
    let Some(m) = c.own_method(sym(b"<init>"), sym(b"()V")) else { return Err(t.throw("Ljava/lang/InstantiationException;", &format!("{} has no zero argument constructor", interp_class(c)))) };
    let m: &'static Method = unsafe { &*(m as *const Method) };
    if m.access & ACC_PUBLIC == 0 || c.access & ACC_PUBLIC == 0 {
        let w = unsafe { t.frame.as_ref().and_then(|f| f.prev.as_ref()).map(|f| f.method.class()) };
        if let Some(w) = w { if !std::ptr::eq(w, c) && w.loader() != 0 && (m.access & ACC_PRIVATE != 0 || w.package() != c.package() || w.loader() != c.loader()) {
            return Err(t.throw("Ljava/lang/IllegalAccessException;", &format!("{} is not accessible from {}", interp::pretty(m).trim_start_matches("void "), interp_class(w))));
        } }
    }
    interp::init_class(t, c)?;
    if std::ptr::eq(c, known().string) { return Ok(t.string16(&[])? as u64); }
    let o = t.new_object(c)?;
    t.call(m, &[o])?;
    Ok(o as u64)
}
fn interp_class(c: &Class) -> String { format!("java.lang.Class<{}>", c.java_name()) }

macro_rules! prims { ($($n:literal $d:literal $k:literal $e:expr);* $(;)?) => { &[$(
    (concat!("Ljava/lang/reflect/Field;->get", $n, "(Ljava/lang/Object;)", $d), { let n: Native = |t, a| get_prim(t, a, $k); n }),
    (concat!("Ljava/lang/reflect/Field;->set", $n, "(Ljava/lang/Object;", $d, ")V"), { let n: Native = |t, a| { let f: fn(A) -> u64 = $e; set_prim(t, a, $k, f(a)) }; n }),
)*] as Table }; }
const FIELDS: Table = prims! {
    "Boolean" "Z" b'Z' |a| a.r(2) as u64; "Byte" "B" b'B' |a| a.r(2) as u64; "Char" "C" b'C' |a| a.r(2) as u64; "Short" "S" b'S' |a| a.r(2) as u64;
    "Int" "I" b'I' |a| a.r(2) as u64; "Float" "F" b'F' |a| a.r(2) as u64; "Long" "J" b'J' |a| a.j(2) as u64; "Double" "D" b'D' |a| a.j(2) as u64;
};

const REST: Table = &[
    ("Ljava/lang/Class;->classForName(Ljava/lang/String;ZLjava/lang/ClassLoader;)Ljava/lang/Class;", class_for_name),
    ("Ljava/lang/Class;->getPrimitiveClass(Ljava/lang/String;)Ljava/lang/Class;", |t, a| {
        let n = text(a.r(0));
        match b"ZBCSIJFDV".iter().find(|&&c| java_name(&[c]) == n) { Some(&c) => Ok(loaded(0, &[c]).unwrap().mirror() as u64), None => Err(t.throw("Ljava/lang/ClassNotFoundException;", &n)) }
    }),
    ("Ljava/lang/Class;->getNameNative()Ljava/lang/String;", |t, a| { let s = t.string(&of_mirror(a.r(0)).java_name())?; Ok(t.intern(s) as u64) }),
    ("Ljava/lang/Class;->isAssignableFrom(Ljava/lang/Class;)Z", |t, a| { if a.r(1) == 0 { return Err(t.npe("cls == null")); } Ok(of_mirror(a.r(1)).assignable(of_mirror(a.r(0))) as u64) }),
    ("Ljava/lang/Class;->isInstance(Ljava/lang/Object;)Z", |_, a| Ok((a.r(1) != 0 && class_of(a.r(1)).assignable(of_mirror(a.r(0)))) as u64)),
    ("Ljava/lang/Class;->newInstance()Ljava/lang/Object;", new_instance),
    ("Ljava/lang/Class;->getInterfacesInternal()[Ljava/lang/Class;", |t, a| { let c = of_mirror(a.r(0)); if c.interfaces.is_empty() { return Ok(0); } Ok(class_array(t, &c.interfaces)? as u64) }),
    ("Ljava/lang/Class;->getDeclaredConstructorInternal([Ljava/lang/Class;)Ljava/lang/reflect/Constructor;", |t, a| {
        let c = of_mirror(a.r(0));
        let Some(mut s) = sig_prefix(a.r(1)) else { return Ok(0) };
        s.push(b'V');
        match c.methods.iter().find(|m| m.is_ctor() && sym_name(m.sig) == s) { Some(m) => Ok(new_method(t, m)? as u64), None => Ok(0) }
    }),
    ("Ljava/lang/Class;->getDeclaredConstructorsInternal(Z)[Ljava/lang/reflect/Constructor;", |t, a| { let v: Vec<&'static Method> = of_mirror(a.r(0)).methods.iter().filter(|m| m.is_ctor() && (!a.b(1) || m.access & ACC_PUBLIC != 0)).collect(); Ok(fill(t, "Ljava/lang/reflect/Constructor;", &v, new_method)? as u64) }),
    ("Ljava/lang/Class;->getDeclaredMethodsUnchecked(Z)[Ljava/lang/reflect/Method;", |t, a| {
        let v: Vec<&'static Method> = of_mirror(a.r(0)).methods.iter().filter(|m| m.access & ACC_CONSTRUCTOR == 0 && (!a.b(1) || m.access & ACC_PUBLIC != 0)).collect();
        for m in &v { return_type(t, m)?; param_types(t, m)?; }
        Ok(fill(t, "Ljava/lang/reflect/Method;", &v, new_method)? as u64)
    }),
    ("Ljava/lang/Class;->getDeclaredMethodInternal(Ljava/lang/String;[Ljava/lang/Class;)Ljava/lang/reflect/Method;", |t, a| Ok(declared_method(t, of_mirror(a.r(0)), a.r(1), a.r(2))? as u64)),
    ("Ljava/lang/Class;->getDeclaredFields()[Ljava/lang/reflect/Field;", |t, a| { let v: Vec<&'static Field> = of_mirror(a.r(0)).fields.iter().collect(); Ok(fill(t, "Ljava/lang/reflect/Field;", &v, new_field)? as u64) }),
    ("Ljava/lang/Class;->getDeclaredFieldsUnchecked(Z)[Ljava/lang/reflect/Field;", |t, a| { let v: Vec<&'static Field> = of_mirror(a.r(0)).fields.iter().filter(|f| !a.b(1) || f.access & ACC_PUBLIC != 0).collect(); Ok(fill(t, "Ljava/lang/reflect/Field;", &v, new_field)? as u64) }),
    ("Ljava/lang/Class;->getPublicDeclaredFields()[Ljava/lang/reflect/Field;", |t, a| { let v: Vec<&'static Field> = of_mirror(a.r(0)).fields.iter().filter(|f| f.access & ACC_PUBLIC != 0).collect(); Ok(fill(t, "Ljava/lang/reflect/Field;", &v, new_field)? as u64) }),
    ("Ljava/lang/Class;->getDeclaredField(Ljava/lang/String;)Ljava/lang/reflect/Field;", |t, a| {
        if a.r(1) == 0 { return Err(t.npe("name == null")); }
        let (c, n) = (of_mirror(a.r(0)), text(a.r(1)));
        match c.fields.iter().find(|f| sym_name(f.name) == n.as_bytes()) { Some(f) => Ok(new_field(t, f)? as u64), None => Err(t.throw("Ljava/lang/NoSuchFieldException;", &format!("No field {n} in class {}; (declaration of '{}' appears in {})", c.name(), c.java_name(), c.dex.map_or("", |d| &d.path)))) }
    }),
    ("Ljava/lang/Class;->getPublicFieldRecursive(Ljava/lang/String;)Ljava/lang/reflect/Field;", |t, a| {
        fn go(c: &'static Class, n: &[u8]) -> Option<&'static Field> {
            c.fields.iter().find(|f| f.access & ACC_PUBLIC != 0 && sym_name(f.name) == n).or_else(|| c.interfaces.iter().find_map(|i| go(i, n))).or_else(|| c.sup.and_then(|s| go(s, n)))
        }
        match go(of_mirror(a.r(0)), text(a.r(1)).as_bytes()) { Some(f) => Ok(new_field(t, f)? as u64), None => Ok(0) }
    }),
    ("Ljava/lang/Class;->getDeclaredClasses()[Ljava/lang/Class;", |t, a| {
        let c = of_mirror(a.r(0));
        let mut out = vec![];
        if let Some(f) = c.dex { if let Some(Value::Array(v)) = system(f, &class_set(c), "Ldalvik/annotation/MemberClasses;", "value") { for x in v { if let Value::Type(i) = x.1 { out.push(resolve_class(t, f, i)?); } } } }
        Ok(class_array(t, &out)? as u64)
    }),
    ("Ljava/lang/Class;->getEnclosingClass()Ljava/lang/Class;", |t, a| Ok(enclosing(t, of_mirror(a.r(0)))?.map_or(0, |c| c.mirror()) as u64)),
    ("Ljava/lang/Class;->getDeclaringClass()Ljava/lang/Class;", |t, a| {
        // только у членов класса; у локальных и анонимных — null
        let c = of_mirror(a.r(0));
        let Some(f) = c.dex else { return Ok(0) };
        match system(f, &class_set(c), "Ldalvik/annotation/EnclosingClass;", "value") {
            Some(Value::Type(i)) if !anonymous(c) => Ok(resolve_class(t, f, i)?.mirror() as u64),
            _ => Ok(0),
        }
    }),
    ("Ljava/lang/Class;->getEnclosingMethodNative()Ljava/lang/reflect/Method;", |t, a| enclosing_method(t, of_mirror(a.r(0)), false)),
    ("Ljava/lang/Class;->getEnclosingConstructorNative()Ljava/lang/reflect/Constructor;", |t, a| enclosing_method(t, of_mirror(a.r(0)), true)),
    ("Ljava/lang/Class;->getInnerClassFlags(I)I", |_, a| { let c = of_mirror(a.r(0)); Ok(match c.dex.and_then(|f| system(f, &class_set(c), "Ldalvik/annotation/InnerClass;", "accessFlags")) { Some(Value::Int(v)) => v as u64, _ => a.r(1) as u64 }) }),
    ("Ljava/lang/Class;->getInnerClassName()Ljava/lang/String;", |t, a| { let c = of_mirror(a.r(0)); match c.dex.and_then(|f| system(f, &class_set(c), "Ldalvik/annotation/InnerClass;", "name")) { Some(Value::String(i)) => Ok(interp::resolve_string(t, c.dex.unwrap(), i)? as u64), _ => Ok(0) } }),
    ("Ljava/lang/Class;->isAnonymousClass()Z", |_, a| Ok(anonymous(of_mirror(a.r(0))) as u64)),
    ("Ljava/lang/Class;->getSignatureAnnotation()[Ljava/lang/String;", |t, a| { let c = of_mirror(a.r(0)); signature(t, c.dex, &class_set(c)) }),
    ("Ljava/lang/Class;->isDeclaredAnnotationPresent(Ljava/lang/Class;)Z", |_, a| { let c = of_mirror(a.r(0)); Ok(has(c.dex, &class_set(c), a.r(1)) as u64) }),
    ("Ljava/lang/Class;->getDeclaredAnnotation(Ljava/lang/Class;)Ljava/lang/annotation/Annotation;", |t, a| { let c = of_mirror(a.r(0)); Ok(one_annotation(t, c.dex, class_set(c), a.r(1))? as u64) }),
    ("Ljava/lang/Class;->getDeclaredAnnotations()[Ljava/lang/annotation/Annotation;", |t, a| { let c = of_mirror(a.r(0)); Ok(runtime_annotations(t, c.dex, class_set(c))? as u64) }),

    ("Ljava/lang/reflect/Executable;->getAnnotationNative(Ljava/lang/Class;)Ljava/lang/annotation/Annotation;", |t, a| { let m = method_of(t, a.r(0))?; Ok(one_annotation(t, m.class().dex, method_set(m), a.r(1))? as u64) }),
    ("Ljava/lang/reflect/Executable;->getDeclaredAnnotationsNative()[Ljava/lang/annotation/Annotation;", |t, a| { let m = method_of(t, a.r(0))?; Ok(runtime_annotations(t, m.class().dex, method_set(m))? as u64) }),
    ("Ljava/lang/reflect/Executable;->isAnnotationPresentNative(Ljava/lang/Class;)Z", |t, a| { let m = method_of(t, a.r(0))?; Ok(has(m.class().dex, &method_set(m), a.r(1)) as u64) }),
    ("Ljava/lang/reflect/Executable;->getParameterAnnotationsNative()[[Ljava/lang/annotation/Annotation;", |t, a| {
        let m = method_of(t, a.r(0))?;
        let Some((f, sets)) = param_sets(m) else { return Ok(0) };
        let out = t.array_of("[Ljava/lang/annotation/Annotation;", sets.len())?;
        for (i, &s) in sets.iter().enumerate() { let v = runtime_annotations(t, Some(f), set(f, s))?; array_mut::<Ref>(out)[i] = v; }
        Ok(out as u64)
    }),
    ("Ljava/lang/reflect/Parameter;->getAnnotationNative(Ljava/lang/reflect/Executable;ILjava/lang/Class;)Ljava/lang/annotation/Annotation;", |t, a| {
        let m = method_of(t, a.r(0))?;
        match param_sets(m).and_then(|(f, s)| s.get(a.u(1)).map(|&s| (f, s))) { Some((f, s)) => Ok(one_annotation(t, Some(f), set(f, s), a.r(2))? as u64), None => Ok(0) }
    }),
    ("Ljava/lang/reflect/Executable;->getParameters0()[Ljava/lang/reflect/Parameter;", |t, a| {
        let m = method_of(t, a.r(0))?;
        let Some(f) = m.class().dex else { return Ok(0) };
        let v = method_set(m);
        let (Some(Value::Array(n)), Some(Value::Array(fl))) = (system(f, &v, "Ldalvik/annotation/MethodParameters;", "names"), system(f, &v, "Ldalvik/annotation/MethodParameters;", "accessFlags")) else { return Ok(0) };
        let out = t.array_of("Ljava/lang/reflect/Parameter;", n.len())?;
        for i in 0..n.len() {
            let name = if let Value::String(s) = n[i].1 { interp::resolve_string(t, f, s)? } else { 0 };
            let flags = if let Some(Value::Int(x)) = fl.get(i).map(|x| &x.1) { *x as u32 } else { 0 };
            let p = new_with(t, "Ljava/lang/reflect/Parameter;", "(Ljava/lang/String;ILjava/lang/reflect/Executable;I)V", &[name, flags, a.r(0), i as u32])?;
            array_mut::<Ref>(out)[i] = p;
        }
        Ok(out as u64)
    }),
    ("Ljava/lang/reflect/Executable;->getSignatureAnnotation()[Ljava/lang/String;", |t, a| { let m = method_of(t, a.r(0))?; signature(t, m.class().dex, &method_set(m)) }),
    ("Ljava/lang/reflect/Executable;->compareMethodParametersInternal(Ljava/lang/reflect/Method;)I", |t, a| {
        let (x, y) = (method_of(t, a.r(0))?, method_of(t, a.r(1))?);
        let (p, q) = (interp::params(sym_name(x.sig)), interp::params(sym_name(y.sig)));
        Ok(p.len().cmp(&q.len()).then_with(|| p.cmp(&q)) as i32 as u64)
    }),
    ("Ljava/lang/reflect/Executable;->getMethodNameInternal()Ljava/lang/String;", |t, a| { let m = method_of(t, a.r(0))?; let s = t.string(&m.name_str())?; Ok(t.intern(s) as u64) }),
    ("Ljava/lang/reflect/Executable;->getMethodReturnTypeInternal()Ljava/lang/Class;", |t, a| { let m = method_of(t, a.r(0))?; Ok(return_type(t, m)?.mirror() as u64) }),
    ("Ljava/lang/reflect/Executable;->getParameterCountInternal()I", |t, a| Ok((method_of(t, a.r(0))?.shorty.len() - 1) as u64)),
    ("Ljava/lang/reflect/Executable;->getParameterTypesInternal()[Ljava/lang/Class;", |t, a| { let m = method_of(t, a.r(0))?; if m.shorty.len() == 1 { return Ok(0); } let v = param_types(t, m)?; Ok(class_array(t, &v)? as u64) }),
    ("Ljava/lang/reflect/Method;->getExceptionTypes()[Ljava/lang/Class;", |t, a| { let m = method_of(t, a.r(0))?; Ok(thrown(t, m)? as u64) }),
    ("Ljava/lang/reflect/Constructor;->getExceptionTypes()[Ljava/lang/Class;", |t, a| { let m = method_of(t, a.r(0))?; Ok(thrown(t, m)? as u64) }),
    ("Ljava/lang/reflect/Method;->getDefaultValue()Ljava/lang/Object;", |t, a| {
        let m = method_of(t, a.r(0))?;
        let Some(f) = m.class().dex else { return Ok(0) };
        let Some(Value::Annotation(d)) = system(f, &class_set(m.class()), "Ldalvik/annotation/AnnotationDefault;", "value") else { return Ok(0) };
        let ty = return_type(t, m)?;
        match d.elems.iter().find(|(n, _)| f.dex.string(*n).is_ok_and(|s| s.0 == sym_name(m.name))) { Some((_, v)) => Ok(make_value(t, f, v, ty)? as u64), None => Ok(0) }
    }),
    ("Ljava/lang/reflect/Method;->invoke(Ljava/lang/Object;[Ljava/lang/Object;)Ljava/lang/Object;", invoke),
    ("Ljava/lang/reflect/Constructor;->newInstance0([Ljava/lang/Object;)Ljava/lang/Object;", construct),
    ("Ljava/lang/reflect/Constructor;->newInstanceFromSerialization(Ljava/lang/Class;Ljava/lang/Class;)Ljava/lang/Object;", |t, a| {
        // объект класса `a1`, но конструктор — предка `a0`
        let (ctor, c) = (of_mirror(a.r(0)), of_mirror(a.r(1)));
        interp::init_class(t, c)?;
        let o = t.new_object(c)?;
        t.call(ctor.method("<init>", "()V"), &[o])?;
        Ok(o as u64)
    }),
    ("Ljava/lang/reflect/Proxy;->generateProxy(Ljava/lang/String;[Ljava/lang/Class;Ljava/lang/ClassLoader;[Ljava/lang/reflect/Method;[[Ljava/lang/Class;)Ljava/lang/Class;", generate_proxy),

    ("Ljava/lang/reflect/Field;->get(Ljava/lang/Object;)Ljava/lang/Object;", |t, a| { let (f, o) = place(t, a, false)?; Ok(boxed(t, f.desc[0], interp::get_raw(o, f.off(), f.desc[0]))? as u64) }),
    ("Ljava/lang/reflect/Field;->set(Ljava/lang/Object;Ljava/lang/Object;)V", |t, a| {
        let (f, o) = place(t, a, true)?;
        let v = a.r(2);
        if f.is_ref() {
            let ty = find_class(t, f.class().loader(), f.desc)?;
            if v != 0 && !class_of(v).assignable(ty) { return Err(iae(t, &format!("field {}.{} has type {}, got {}", f.class().java_name(), String::from_utf8_lossy(sym_name(f.name)), ty.java_name(), class_of(v).java_name()))); }
            heap::put(o, f.off(), v);
            return Ok(0);
        }
        match if v == 0 { None } else { unboxed_kind(v).and_then(|k| widen(k, f.desc[0], unboxed(v, k))) } {
            Some(v) => { interp::put_raw(o, f.off(), f.desc[0], v); Ok(0) }
            None => Err(iae(t, &format!("field {}.{} has type {}, got {}", f.class().java_name(), String::from_utf8_lossy(sym_name(f.name)), java_name(f.desc), if v == 0 { "null".into() } else { class_of(v).java_name() }))),
        }
    }),
    ("Ljava/lang/reflect/Field;->getArtField()J", |t, a| Ok(field_of(t, a.r(0))? as *const Field as u64)),
    ("Ljava/lang/reflect/Field;->getNameInternal()Ljava/lang/String;", |t, a| { let f = field_of(t, a.r(0))?; let s = t.string(&String::from_utf8_lossy(sym_name(f.name)))?; Ok(t.intern(s) as u64) }),
    ("Ljava/lang/reflect/Field;->getSignatureAnnotation()[Ljava/lang/String;", |t, a| { let f = field_of(t, a.r(0))?; signature(t, f.class().dex, &field_set(f)) }),
    ("Ljava/lang/reflect/Field;->isAnnotationPresentNative(Ljava/lang/Class;)Z", |t, a| { let f = field_of(t, a.r(0))?; Ok(has(f.class().dex, &field_set(f), a.r(1)) as u64) }),
    ("Ljava/lang/reflect/Field;->getAnnotationNative(Ljava/lang/Class;)Ljava/lang/annotation/Annotation;", |t, a| { let f = field_of(t, a.r(0))?; Ok(one_annotation(t, f.class().dex, field_set(f), a.r(1))? as u64) }),
    ("Ljava/lang/reflect/Field;->getDeclaredAnnotations()[Ljava/lang/annotation/Annotation;", |t, a| { let f = field_of(t, a.r(0))?; Ok(runtime_annotations(t, f.class().dex, field_set(f))? as u64) }),

    ("Ljava/lang/reflect/Array;->createObjectArray(Ljava/lang/Class;I)Ljava/lang/Object;", |t, a| { let c = array_of(t, of_mirror(a.r(0)))?; Ok(t.new_array(c, a.i(1))? as u64) }),
    ("Ljava/lang/reflect/Array;->createMultiArray(Ljava/lang/Class;[I)Ljava/lang/Object;", |t, a| {
        let dims = array::<i32>(a.r(1)).to_vec();
        let mut c = of_mirror(a.r(0));
        for _ in &dims { c = array_of(t, c)?; }
        if let Some((i, n)) = dims.iter().enumerate().find(|(_, &n)| n < 0) { return Err(t.throw("Ljava/lang/NegativeArraySizeException;", &format!("Dimension {i}: {n}"))); }
        fn make(t: &mut Thread, c: &'static Class, d: &[i32]) -> R<Ref> {
            let a = t.new_array(c, d[0])?;
            if d.len() > 1 { for i in 0..d[0] as usize { let x = make(t, c.elem.unwrap(), &d[1..])?; array_mut::<Ref>(a)[i] = x; } }
            Ok(a)
        }
        Ok(make(t, c, &dims)? as u64)
    }),

    ("Ldalvik/system/DexFile;->openDexFileNative(Ljava/lang/String;Ljava/lang/String;ILjava/lang/ClassLoader;[Ldalvik/system/DexPathList$Element;)Ljava/lang/Object;", |t, a| {
        let p = text(a.r(0));
        match DexFile::open(&crate::posix::host(&p).to_string_lossy()) {
            Ok(v) if !v.is_empty() => Ok(cookie(t, &v)? as u64),
            Ok(_) => Err(t.throw("Ljava/io/IOException;", &format!("Failed to open dex files from {p} because: Entry not found"))),
            Err(e) => Err(t.throw("Ljava/io/IOException;", &format!("No original dex files found for dex location {p}: {e}"))),
        }
    }),
    ("Ldalvik/system/DexFile;->openInMemoryDexFilesNative([Ljava/nio/ByteBuffer;[[B[I[ILjava/lang/ClassLoader;[Ldalvik/system/DexPathList$Element;)Ljava/lang/Object;", |t, a| {
        let mut v = vec![];
        for i in 0..array_len(a.r(0)) {
            let (arr, from, to) = (array::<Ref>(a.r(1))[i], array::<i32>(a.r(2))[i] as usize, array::<i32>(a.r(3))[i] as usize);
            let b = if arr != 0 { array::<u8>(arr)[from..to].to_vec() } else {
                let p: i64 = heap::get(array::<Ref>(a.r(0))[i], joff!(t, "Ljava/nio/Buffer;", "address", "J"));
                unsafe { std::slice::from_raw_parts((p as usize + from) as *const u8, to - from) }.to_vec()
            };
            match DexFile::new(Box::leak(b.into_boxed_slice()), "Anonymous-DexFile") { Ok(f) => v.push(f), Err(e) => return Err(t.throw("Ljava/io/IOException;", &e)) }
        }
        Ok(cookie(t, &v)? as u64)
    }),
    ("Ldalvik/system/DexFile;->defineClassNative(Ljava/lang/String;Ljava/lang/ClassLoader;Ljava/lang/Object;Ldalvik/system/DexFile;)Ljava/lang/Class;", |t, a| {
        let d = descriptor(&text(a.r(0)));
        let loader = real_loader(a.r(1));
        for f in files(a.r(2)) {
            if f.find_def(&d).is_none() { continue; }
            f.loader.store(loader, Release);
            return Ok(define(t, f, &d, loader)?.mirror() as u64);
        }
        Ok(0)
    }),
    ("Ldalvik/system/DexFile;->getClassNameList(Ljava/lang/Object;)[Ljava/lang/String;", |t, a| {
        let mut v = vec![];
        for f in files(a.r(0)) { for i in 0..f.dex.class_count() { if let Ok(n) = f.dex.class(i).and_then(|c| f.dex.type_name(c.class)) { v.push(java_name(n)); } } }
        Ok(t.string_array(&v)? as u64)
    }),
    ("Ldalvik/system/DexFile;->closeDexFile(Ljava/lang/Object;)Z", |_, _| Ok(1)),
    ("Ldalvik/system/DexFile;->isBackedByOatFile(Ljava/lang/Object;)Z", nop), ("Ldalvik/system/DexFile;->setTrusted(Ljava/lang/Object;)V", nop), ("Ldalvik/system/DexFile;->isDexOptNeeded(Ljava/lang/String;)Z", nop),
    ("Ldalvik/system/DexFile;->verifyInBackgroundNative(Ljava/lang/Object;Ljava/lang/ClassLoader;Ljava/lang/String;)V", nop), ("Ldalvik/system/DexFile;->getStaticSizeOfDexFile(Ljava/lang/Object;)J", nop),
    ("Ldalvik/system/DexFile;->getClassLoaderContext(Ljava/lang/ClassLoader;[Ldalvik/system/DexPathList$Element;)Ljava/lang/String;", nop),
    ("Ldalvik/system/BaseDexClassLoader;->computeClassLoaderContextsNative()[Ljava/lang/String;", |t, _| Ok(t.string_array(&[])? as u64)),
    ("Ljava/io/ObjectStreamClass;->hasStaticInitializer(Ljava/lang/Class;Z)Z", |_, a| {
        let mut c = Some(of_mirror(a.r(0)));
        while let Some(x) = c { if x.methods.iter().any(|m| sym_name(m.name) == b"<clinit>") { return Ok(1); } c = if a.b(1) { x.sup } else { None }; }
        Ok(0)
    }),
];
fn anonymous(c: &'static Class) -> bool { c.dex.and_then(|f| system(f, &class_set(c), "Ldalvik/annotation/InnerClass;", "accessFlags").map(|_| system(f, &class_set(c), "Ldalvik/annotation/InnerClass;", "name"))).is_some_and(|n| !matches!(n, Some(Value::String(_)))) }
fn param_sets(m: &'static Method) -> Option<(&'static DexFile, Vec<u32>)> {
    let (f, d) = directory(m.class())?;
    let off = pick(&d.params, m.id) as usize;
    if off == 0 { return None; }
    let b = f.dex.bytes();
    let u = |o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap());
    Some((f, (0..u(off) as usize).map(|i| u(off + 4 + i * 4)).collect()))
}

pub static TABLE: &[(&str, Native)] = &{
    let mut out: [(&str, Native); FIELDS.len() + REST.len()] = [("", nop as Native); FIELDS.len() + REST.len()];
    let (mut i, mut k) = (0, 0);
    while i < FIELDS.len() { out[k] = FIELDS[i]; i += 1; k += 1; }
    i = 0;
    while i < REST.len() { out[k] = REST[i]; i += 1; k += 1; }
    out
};
