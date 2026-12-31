//! sun.misc.Unsafe и libcore.io.Memory: прямой доступ к полям и к памяти вне кучи.
use super::*;
use crate::heap;
use std::sync::atomic::{fence, AtomicU32, AtomicU64};

/// Адрес поля; без объекта смещение — уже адрес.
fn p<T>(o: Ref, off: i64) -> *mut T { if o == 0 { off as *mut T } else { heap::at(o, off as usize) } }

unsafe fn pv<T>(o: Ref, off: i64, v: T) { unsafe { p::<T>(o, off).write_unaligned(v) } }
macro_rules! get { ($o:expr, $off:expr, $t:ty) => { unsafe { p::<$t>($o, $off).read_unaligned() } }; }
macro_rules! put { ($o:expr, $off:expr, $v:expr) => { { let v = $v; unsafe { pv($o, $off, v) } } }; }
macro_rules! access {
    ($($n:literal $d:literal $t:ty as $r:ty, $v:ident => $e:expr);* $(;)?) => { &[$(
        (concat!("Lsun/misc/Unsafe;->get", $n, "(J)", $d), { let n: Native = |_, a| Ok(get!(0, a.j(1), $t) as $r as u64); n }),
        (concat!("Lsun/misc/Unsafe;->get", $n, "(Ljava/lang/Object;J)", $d), { let n: Native = |_, a| Ok(get!(a.r(1), a.j(2), $t) as $r as u64); n }),
        (concat!("Lsun/misc/Unsafe;->put", $n, "(J", $d, ")V"), { let n: Native = |_, a| { let $v = (a, 3); put!(0, a.j(1), $e as $t); Ok(0) }; n }),
        (concat!("Lsun/misc/Unsafe;->put", $n, "(Ljava/lang/Object;J", $d, ")V"), { let n: Native = |_, a| { let $v = (a, 4); put!(a.r(1), a.j(2), $e as $t); Ok(0) }; n }),
    )*] as Table };
}
const PLAIN: Table = access! {
    "Byte" "B" i8 as i64, v => v.0.i(v.1) as i8;
    "Boolean" "Z" u8 as u64, v => v.0.r(v.1) as u8;
    "Char" "C" u16 as u64, v => v.0.r(v.1) as u16;
    "Short" "S" i16 as i64, v => v.0.r(v.1) as i16;
    "Int" "I" i32 as i64, v => v.0.i(v.1);
    "Float" "F" u32 as u64, v => v.0.r(v.1);
    "Long" "J" i64 as i64, v => v.0.j(v.1);
    "Double" "D" i64 as i64, v => v.0.j(v.1);
};

pub fn a32(o: Ref, off: i64) -> &'static AtomicU32 { unsafe { &*p(o, off) } }
pub fn a64(o: Ref, off: i64) -> &'static AtomicU64 { unsafe { &*p(o, off) } }

fn shift(c: Ref) -> u32 { shift_of(of_mirror(c).desc[0]) as u32 }

macro_rules! peek { ($n:literal, $d:literal, $t:ty, $e:expr) => {
    (concat!("Llibcore/io/Memory;->peek", $n, "Array(J", $d, "IIZ)V"), |_, a| {
        let (src, dst, at, n, swap) = (a.j(0) as *const $t, a.r(2), a.u(3), a.u(4), a.b(5));
        let out = &mut array_mut::<$t>(dst)[at..at + n];
        for (i, o) in out.iter_mut().enumerate() { let v = unsafe { src.add(i).read_unaligned() }; *o = if swap { v.swap_bytes() } else { v }; }
        Ok(0)
    }) }; }
macro_rules! poke { ($n:literal, $d:literal, $t:ty) => {
    (concat!("Llibcore/io/Memory;->poke", $n, "Array(J", $d, "IIZ)V"), |_, a| {
        let (dst, src, at, n, swap) = (a.j(0) as *mut $t, a.r(2), a.u(3), a.u(4), a.b(5));
        for (i, &v) in array::<$t>(src)[at..at + n].iter().enumerate() { unsafe { dst.add(i).write_unaligned(if swap { v.swap_bytes() } else { v }) } }
        Ok(0)
    }) }; }

/// Выделенная память с длиной перед ней: освобождать надо тем же размером.
pub fn malloc(n: usize) -> *mut u8 {
    unsafe {
        let l = std::alloc::Layout::from_size_align(n + 16, 16).unwrap();
        let q = std::alloc::alloc(l);
        if q.is_null() { return q; }
        *(q as *mut usize) = n;
        q.add(16)
    }
}
pub fn free(q: *mut u8) {
    if q.is_null() { return; }
    unsafe { let b = q.sub(16); std::alloc::dealloc(b, std::alloc::Layout::from_size_align(*(b as *const usize) + 16, 16).unwrap()) }
}

const REST: Table = &[
    ("Lsun/misc/Unsafe;->getArrayBaseOffsetForComponentType(Ljava/lang/Class;)I", |_, _| Ok(ARRAY_DATA as u64)),
    ("Lsun/misc/Unsafe;->getArrayIndexScaleForComponentType(Ljava/lang/Class;)I", |_, a| Ok(1 << shift(a.r(0)))),
    ("Lsun/misc/Unsafe;->addressSize()I", |_, _| Ok(8)),
    ("Lsun/misc/Unsafe;->pageSize()I", |_, _| Ok(4096)),
    ("Lsun/misc/Unsafe;->allocateInstance(Ljava/lang/Class;)Ljava/lang/Object;", |t, a| {
        let c = of_mirror(a.r(1));
        crate::interp::init_class(t, c)?;
        if c.access & (ACC_ABSTRACT | ACC_INTERFACE) != 0 || c.is_array() || c.prim != 0 { return Err(t.throw("Ljava/lang/InstantiationException;", &c.java_name())); }
        Ok(t.new_object(c)? as u64)
    }),
    ("Lsun/misc/Unsafe;->allocateMemory(J)J", |_, a| Ok(malloc(a.j(1) as usize) as u64)),
    ("Lsun/misc/Unsafe;->freeMemory(J)V", |_, a| { free(a.j(1) as *mut u8); Ok(0) }),
    ("Lsun/misc/Unsafe;->setMemory(JJB)V", |_, a| { unsafe { std::ptr::write_bytes(a.j(1) as *mut u8, a.r(5) as u8, a.j(3) as usize) }; Ok(0) }),
    ("Lsun/misc/Unsafe;->copyMemory(JJJ)V", |_, a| { unsafe { std::ptr::copy(a.j(1) as *const u8, a.j(3) as *mut u8, a.j(5) as usize) }; Ok(0) }),
    ("Lsun/misc/Unsafe;->copyMemoryFromPrimitiveArray(Ljava/lang/Object;JJJ)V", |_, a| { unsafe { std::ptr::copy(p::<u8>(a.r(1), a.j(2)), a.j(4) as *mut u8, a.j(6) as usize) }; Ok(0) }),
    ("Lsun/misc/Unsafe;->copyMemoryToPrimitiveArray(JLjava/lang/Object;JJ)V", |_, a| { unsafe { std::ptr::copy(a.j(1) as *const u8, p::<u8>(a.r(3), a.j(4)), a.j(6) as usize) }; Ok(0) }),
    ("Lsun/misc/Unsafe;->compareAndSwapInt(Ljava/lang/Object;JII)Z", |_, a| Ok(a32(a.r(1), a.j(2)).compare_exchange(a.r(4), a.r(5), SeqCst, SeqCst).is_ok() as u64)),
    ("Lsun/misc/Unsafe;->compareAndSwapObject(Ljava/lang/Object;JLjava/lang/Object;Ljava/lang/Object;)Z", |_, a| Ok(a32(a.r(1), a.j(2)).compare_exchange(a.r(4), a.r(5), SeqCst, SeqCst).is_ok() as u64)),
    ("Lsun/misc/Unsafe;->compareAndSwapLong(Ljava/lang/Object;JJJ)Z", |_, a| Ok(a64(a.r(1), a.j(2)).compare_exchange(a.j(4) as u64, a.j(6) as u64, SeqCst, SeqCst).is_ok() as u64)),
    ("Lsun/misc/Unsafe;->fullFence()V", |_, _| { fence(SeqCst); Ok(0) }),
    ("Lsun/misc/Unsafe;->loadFence()V", |_, _| { fence(Acquire); Ok(0) }),
    ("Lsun/misc/Unsafe;->storeFence()V", |_, _| { fence(Release); Ok(0) }),
    ("Lsun/misc/Unsafe;->getIntVolatile(Ljava/lang/Object;J)I", |_, a| Ok(a32(a.r(1), a.j(2)).load(SeqCst) as u64)),
    ("Lsun/misc/Unsafe;->getObjectVolatile(Ljava/lang/Object;J)Ljava/lang/Object;", |_, a| Ok(a32(a.r(1), a.j(2)).load(SeqCst) as u64)),
    ("Lsun/misc/Unsafe;->getObject(Ljava/lang/Object;J)Ljava/lang/Object;", |_, a| Ok(a32(a.r(1), a.j(2)).load(Relaxed) as u64)),
    ("Lsun/misc/Unsafe;->getLongVolatile(Ljava/lang/Object;J)J", |_, a| Ok(a64(a.r(1), a.j(2)).load(SeqCst))),
    ("Lsun/misc/Unsafe;->putIntVolatile(Ljava/lang/Object;JI)V", |_, a| { a32(a.r(1), a.j(2)).store(a.r(4), SeqCst); Ok(0) }),
    ("Lsun/misc/Unsafe;->putObjectVolatile(Ljava/lang/Object;JLjava/lang/Object;)V", |_, a| { a32(a.r(1), a.j(2)).store(a.r(4), SeqCst); Ok(0) }),
    ("Lsun/misc/Unsafe;->putObject(Ljava/lang/Object;JLjava/lang/Object;)V", |_, a| { a32(a.r(1), a.j(2)).store(a.r(4), Relaxed); Ok(0) }),
    ("Lsun/misc/Unsafe;->putLongVolatile(Ljava/lang/Object;JJ)V", |_, a| { a64(a.r(1), a.j(2)).store(a.j(4) as u64, SeqCst); Ok(0) }),
    ("Lsun/misc/Unsafe;->putOrderedInt(Ljava/lang/Object;JI)V", |_, a| { a32(a.r(1), a.j(2)).store(a.r(4), Release); Ok(0) }),
    ("Lsun/misc/Unsafe;->putOrderedObject(Ljava/lang/Object;JLjava/lang/Object;)V", |_, a| { a32(a.r(1), a.j(2)).store(a.r(4), Release); Ok(0) }),
    ("Lsun/misc/Unsafe;->putOrderedLong(Ljava/lang/Object;JJ)V", |_, a| { a64(a.r(1), a.j(2)).store(a.j(4) as u64, Release); Ok(0) }),
    ("Lsun/misc/Unsafe;->park(ZJ)V", |t, a| {
        let (abs, v) = (a.b(1), a.j(2));
        let time = if !abs && v == 0 { None } else if abs { Some(std::time::Duration::from_millis((v - super::lang::now_millis()).max(0) as u64)) } else { Some(std::time::Duration::from_nanos(v.max(0) as u64)) };
        if time.is_none_or(|d| !d.is_zero()) { park(t, time); }
        Ok(0)
    }),
    ("Lsun/misc/Unsafe;->unpark(Ljava/lang/Object;)V", |t, a| {
        let o = a.r(1);
        if o == 0 { return Ok(0); }
        // nativePeer — указатель на Shared; потоки живут под замком объекта lock, поэтому сверяем со списком
        match threads().into_iter().find(|s| s.object.load(Relaxed) == o) {
            Some(s) => unpark(s),
            None => heap::put(o, crate::joff!(t, "Ljava/lang/Thread;", "unparkedBeforeStart", "Z"), 1u8),
        }
        Ok(0)
    }),

    ("Llibcore/io/Memory;->memmove(Ljava/lang/Object;ILjava/lang/Object;IJ)V", |_, a| { unsafe { std::ptr::copy(heap::at::<u8>(a.r(2), ARRAY_DATA + a.u(3)), heap::at::<u8>(a.r(0), ARRAY_DATA + a.u(1)), a.j(4) as usize) }; Ok(0) }),
    ("Llibcore/io/Memory;->peekByte(J)B", |_, a| Ok(get!(0, a.j(0), i8) as i64 as u64)),
    ("Llibcore/io/Memory;->peekShortNative(J)S", |_, a| Ok(get!(0, a.j(0), i16) as i64 as u64)),
    ("Llibcore/io/Memory;->peekIntNative(J)I", |_, a| Ok(get!(0, a.j(0), i32) as i64 as u64)),
    ("Llibcore/io/Memory;->peekLongNative(J)J", |_, a| Ok(get!(0, a.j(0), i64) as u64)),
    ("Llibcore/io/Memory;->pokeByte(JB)V", |_, a| { put!(0, a.j(0), a.i(2) as i8); Ok(0) }),
    ("Llibcore/io/Memory;->pokeShortNative(JS)V", |_, a| { put!(0, a.j(0), a.i(2) as i16); Ok(0) }),
    ("Llibcore/io/Memory;->pokeIntNative(JI)V", |_, a| { put!(0, a.j(0), a.i(2)); Ok(0) }),
    ("Llibcore/io/Memory;->pokeLongNative(JJ)V", |_, a| { put!(0, a.j(0), a.j(2)); Ok(0) }),
    ("Llibcore/io/Memory;->peekByteArray(J[BII)V", |_, a| { unsafe { std::ptr::copy(a.j(0) as *const u8, array_mut::<u8>(a.r(2)).as_mut_ptr().add(a.u(3)), a.u(4)) }; Ok(0) }),
    ("Llibcore/io/Memory;->pokeByteArray(J[BII)V", |_, a| { unsafe { std::ptr::copy(array::<u8>(a.r(2)).as_ptr().add(a.u(3)), a.j(0) as *mut u8, a.u(4)) }; Ok(0) }),
    peek!("Char", "[C", u16, 0), peek!("Short", "[S", u16, 0), peek!("Int", "[I", u32, 0), peek!("Float", "[F", u32, 0), peek!("Long", "[J", u64, 0), peek!("Double", "[D", u64, 0),
    poke!("Char", "[C", u16), poke!("Short", "[S", u16), poke!("Int", "[I", u32), poke!("Float", "[F", u32), poke!("Long", "[J", u64), poke!("Double", "[D", u64),
    ("Llibcore/io/Memory;->unsafeBulkGet(Ljava/lang/Object;II[BIIZ)V", |_, a| {
        // dst, dstOffset (элементы), byteCount, src, srcOffset, размер элемента, перевернуть
        let (dst, at, n, src, from, sz, swap) = (a.r(0), a.u(1), a.u(2), a.r(3), a.u(4), a.u(5), a.b(6));
        bulk(heap::at::<u8>(src, ARRAY_DATA + from), heap::at::<u8>(dst, ARRAY_DATA + at * sz), n, sz, swap);
        Ok(0)
    }),
    ("Llibcore/io/Memory;->unsafeBulkPut([BIILjava/lang/Object;IIZ)V", |_, a| {
        let (dst, at, n, src, from, sz, swap) = (a.r(0), a.u(1), a.u(2), a.r(3), a.u(4), a.u(5), a.b(6));
        bulk(heap::at::<u8>(src, ARRAY_DATA + from * sz), heap::at::<u8>(dst, ARRAY_DATA + at), n, sz, swap);
        Ok(0)
    }),
];
fn bulk(src: *const u8, dst: *mut u8, n: usize, size: usize, swap: bool) {
    unsafe {
        std::ptr::copy(src, dst, n);
        if swap { for c in std::slice::from_raw_parts_mut(dst, n).chunks_exact_mut(size) { c.reverse(); } }
    }
}

pub static TABLE: &[(&str, Native)] = &{
    let mut out: [(&str, Native); PLAIN.len() + REST.len()] = [("", super::lang::nop as Native); PLAIN.len() + REST.len()];
    let (mut i, mut k) = (0, 0);
    while i < PLAIN.len() { out[k] = PLAIN[i]; i += 1; k += 1; }
    i = 0;
    while i < REST.len() { out[k] = REST[i]; i += 1; k += 1; }
    out
};
