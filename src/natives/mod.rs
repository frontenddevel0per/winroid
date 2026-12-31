//! Нативные методы Android: то, что в телефоне написано на C++, здесь — на Rust.
//!
//! Метод ищется по полному имени при первом вызове. В таблицах есть и обычные методы Java, которые движок
//! подменяет ради скорости (`overrides`).
use crate::{class::*, heap::Ref, thread::*};
use std::{collections::HashMap, sync::{atomic::Ordering::*, OnceLock}};

pub mod android;
pub mod bignum;
pub mod consts;
pub mod crypto;
pub mod icu;
pub mod io;
pub mod lang;
pub mod memory;
pub mod reflect;
pub mod regex;
pub mod tls;
pub mod unixfs;
pub mod zip;

/// Аргументы: слова подряд, this — нулевое. long и double занимают два.
#[derive(Clone, Copy)]
pub struct A(pub *const u32);
impl A {
    #[inline(always)]
    pub fn r(self, i: usize) -> Ref { unsafe { *self.0.add(i) } }
    #[inline(always)]
    pub fn i(self, i: usize) -> i32 { self.r(i) as i32 }
    #[inline(always)]
    pub fn u(self, i: usize) -> usize { self.i(i) as usize }
    #[inline(always)]
    pub fn b(self, i: usize) -> bool { self.r(i) as u8 != 0 }
    #[inline(always)]
    pub fn j(self, i: usize) -> i64 { (self.r(i) as u64 | (self.r(i + 1) as u64) << 32) as i64 }
    #[inline(always)]
    pub fn f(self, i: usize) -> f32 { f32::from_bits(self.r(i)) }
    #[inline(always)]
    pub fn d(self, i: usize) -> f64 { f64::from_bits(self.j(i) as u64) }
}
pub type Native = fn(&mut Thread, A) -> R<u64>;
pub type Table = &'static [(&'static str, Native)];

fn table() -> &'static HashMap<&'static str, Native> {
    static T: OnceLock<HashMap<&'static str, Native>> = OnceLock::new();
    T.get_or_init(|| [lang::TABLE, memory::TABLE, reflect::TABLE, io::TABLE, unixfs::TABLE, unixfs::MORE, zip::TABLE, icu::TABLE, regex::TABLE, bignum::TABLE, crate::handles::TABLE].into_iter().chain(android::tables()).flatten().copied()
        .chain(crypto::full(crypto::TABLE)).chain(crypto::full(tls::TABLE)).collect())
}
pub fn find(full: &str) -> Option<Native> { table().get(full).copied() }

/// Классы, где подменяются и обычные методы Java.
pub fn overrides(desc: &[u8]) -> bool {
    matches!(desc, b"Ljava/lang/String;" | b"Ljava/lang/Class;" | b"Ljava/lang/Math;" | b"Ljava/lang/StringFactory;" | b"Ljava/lang/AbstractStringBuilder;" | b"Ljava/util/Arrays;" | b"Ljava/lang/Integer;"
        | b"Ljava/lang/Character;" | b"Ldalvik/system/VMRuntime;" | b"Llibcore/icu/ICU;" | b"Ljava/lang/invoke/MethodHandles;" | b"Llibcore/util/ZoneInfoDB$TzData;")
}

/// Нативный метод, написанный на Java в support/: класс `a.b.C` → `droid.a.b.C`, статический метод с тем же именем
/// (у методов объекта он первым параметром).
fn java_twin(t: &mut Thread, m: &'static Method) -> Option<&'static Method> {
    let mut d = b"Ldroid/".to_vec();
    d.extend_from_slice(&m.class().desc[1..]);
    if !boot_files().iter().any(|f| f.find_def(&d).is_some()) { return None; }
    let c = find_class(t, 0, &d).ok()?;
    let sig = sym_name(m.sig);
    let sig = if m.is_static() { sig.to_vec() } else { let mut s = b"(".to_vec(); s.extend_from_slice(m.class().desc); s.extend_from_slice(&sig[1..]); s };
    let j = c.own_method(m.name, sym(&sig))?;
    crate::interp::init_class(t, c).ok()?;
    Some(unsafe { &*(j as *const Method) })
}

pub fn call(t: &mut Thread, m: &'static Method, args: *const u32) -> R<u64> {
    let p = m.native.load(Acquire);
    if crate::arm::jni::is_guest(p) { return crate::arm::jni::invoke(t, m, args, p); }
    if !p.is_null() { return unsafe { std::mem::transmute::<*mut (), Native>(p)(t, A(args)) }; }
    if let Some(r) = crate::gles::java(t, m, A(args)) { return r; }
    if m.class().access & ACC_PROXY != 0 { return reflect::proxy_call(t, m, args); }
    if let Some(f) = find(&m.full()) {
        m.native.store(f as *mut (), Release);
        return f(t, A(args));
    }
    if m.class().loader() != 0 && crate::arm::jni::find(t, m) { return crate::arm::jni::invoke(t, m, args, m.native.load(Acquire)); }
    if let Some(j) = java_twin(t, m) { return t.call(j, unsafe { std::slice::from_raw_parts(args, m.ins as usize) }); }
    if m.name_str() == "registerNatives" || m.name_str() == "initIDs" || m.name_str() == "initNative" { return Ok(0); }
    // настройки поверхностей, на которые у нас нет ответа, картинке не мешают
    if matches!(m.class().desc, b"Landroid/view/SurfaceControl;" | b"Landroid/graphics/HardwareRenderer;") && crate::class::sym_name(m.sig).ends_with(b"V") || m.name_str() == "nativeDeferTransactionUntil" { return Ok(0); }
    if m.class().desc.starts_with(b"Landroid/media/") || m.class().desc.starts_with(b"Landroid/opengl/") {
        android::os::log(5, "droid", &format!("не сделано: {}", m.full()));
        m.native.store((|_: &mut Thread, _: A| Ok(0)) as Native as *mut (), Release);
        return Ok(0);
    }
    if std::env::var_os("WR_MISSING").is_some() { eprintln!("нет нативного метода {}\n{}", m.full(), t.trace()); }
    Err(t.throw("Ljava/lang/UnsatisfiedLinkError;", &format!("No implementation found for {}", crate::interp::pretty(m))))
}

/// Адрес класса и метода по именам: один поиск на место вызова.
#[macro_export]
macro_rules! jmethod {
    ($t:expr, $c:expr, $n:expr, $s:expr) => {{
        static M: std::sync::OnceLock<&'static $crate::class::Method> = std::sync::OnceLock::new();
        match M.get() {
            Some(m) => *m,
            None => {
                let c = $crate::class::find_class($t, 0, $c.as_bytes())?;
                $crate::interp::init_class($t, c)?;
                *M.get_or_init(|| c.method($n, $s))
            }
        }
    }};
}
/// Смещение поля объекта.
#[macro_export]
macro_rules! joff {
    ($t:expr, $c:expr, $n:expr, $s:expr) => {{
        static M: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
        match M.get() {
            Some(m) => *m,
            None => { let c = $crate::class::find_class($t, 0, $c.as_bytes())?; *M.get_or_init(|| c.field($n, $s).off()) }
        }
    }};
}

/// Создать объект и вызвать конструктор.
pub fn new_with(t: &mut Thread, class: &str, sig: &str, args: &[u32]) -> R<Ref> {
    let c = find_class(t, 0, class.as_bytes())?;
    crate::interp::init_class(t, c)?;
    let o = t.new_object(c)?;
    let mut v = vec![o];
    v.extend(args);
    t.call(c.method("<init>", sig), &v)?;
    Ok(o)
}
/// long и double — в два слова.
pub fn two(v: i64) -> [u32; 2] { [v as u32, (v >> 32) as u32] }
