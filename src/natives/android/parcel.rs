//! Parcel и Binder. Все службы живут в этом же процессе, поэтому Binder в посылке — номер объекта, а не ссылка ядра.
use super::*;
use crate::{gc, natives::io, posix, vm};

pub enum Item { Binder(u32), Fd(i32) }
#[derive(Default)]
pub struct Parcel { pub d: Vec<u8>, pub pos: usize, pub items: Vec<(usize, Item)>, no_fds: bool, work: i32 }
impl Drop for Parcel { fn drop(&mut self) { self.clear_items(0); } }
const BINDER: u32 = 0x73622a85;
const FD: u32 = 0x66642a85;
const SYST: i32 = 0x53595354;
const NO_WORK: i32 = -1;

fn pad(n: usize) -> usize { n.div_ceil(4) * 4 }
impl Parcel {
    /// Убрать объекты с места `from` и дальше.
    fn clear_items(&mut self, from: usize) {
        self.items.retain(|(at, x)| {
            if *at < from { return true; }
            match x { Item::Binder(g) => gc::global_free(*g), Item::Fd(f) => { let _ = posix::close(*f); } }
            false
        });
    }
    pub fn put(&mut self, b: &[u8]) {
        let end = self.pos + pad(b.len());
        if self.d.len() < end { self.d.resize(end, 0); }
        self.d[self.pos..self.pos + b.len()].copy_from_slice(b);
        self.d[self.pos + b.len()..end].fill(0);
        self.pos = end;
    }
    pub fn put_i(&mut self, v: i32) { self.put(&v.to_le_bytes()); }
    pub fn take(&mut self, n: usize) -> Option<&[u8]> {
        let end = self.pos.checked_add(n.checked_add(3)? / 4 * 4)?;
        if end > self.d.len() { return None; }
        let r = &self.d[self.pos..self.pos + n];
        self.pos = end;
        Some(r)
    }
    pub fn get_i(&mut self) -> i32 { self.take(4).map_or(0, |b| i32::from_le_bytes(b.try_into().unwrap())) }
    fn get_j(&mut self) -> i64 { self.take(8).map_or(0, |b| i64::from_le_bytes(b.try_into().unwrap())) }
    pub fn put_str16(&mut self, s: Option<&[u16]>) {
        let Some(s) = s else { return self.put_i(-1) };
        self.put_i(s.len() as i32);
        let mut b: Vec<u8> = s.iter().flat_map(|c| c.to_le_bytes()).collect();
        b.extend([0, 0]);
        self.put(&b);
    }
    pub fn get_str16(&mut self) -> Option<Vec<u16>> {
        let n = self.get_i();
        if n < 0 { return None; }
        let b = self.take((n as usize).checked_add(1)?.checked_mul(2)?)?;
        Some(b[..n as usize * 2].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect())
    }
    fn put_object(&mut self, kind: u32, v: u64, item: Option<Item>) {
        let at = self.pos;
        let mut b = [0u8; 24];
        b[..4].copy_from_slice(&kind.to_le_bytes());
        b[8..16].copy_from_slice(&v.to_le_bytes());
        self.put(&b);
        if let Some(x) = item { self.items.retain(|i| i.0 != at); self.items.push((at, x)); }
    }
    fn get_object(&mut self) -> Option<&Item> { let at = self.pos; self.take(24)?; self.items.iter().find(|i| i.0 == at).map(|i| &i.1) }
    pub fn put_binder(&mut self, o: Ref) {
        if o == 0 { self.put_object(BINDER, 0, None); } else { let g = gc::global(o); self.put_object(BINDER, g as u64, Some(Item::Binder(g))); }
        self.put_i(0x3f); // стабильность: как у системных
    }
    pub fn get_binder(&mut self) -> Ref { let r = match self.get_object() { Some(Item::Binder(g)) => gc::global_get(*g), _ => 0 }; self.take(4); r }
}
fn p(a: A, i: usize) -> &'static mut Parcel { obj(a, i) }
fn bad(t: &mut Thread, m: &str) -> Exc { t.throw("Landroid/os/BadParcelableException;", m) }
fn slice<'a>(t: &mut Thread, o: Ref, off: i32, n: i32) -> R<&'a [u8]> {
    if o == 0 { return Err(t.npe("byte[] == null")); }
    match array::<u8>(o).get(off as usize..(off as usize).wrapping_add(n as usize)) { Some(b) if off >= 0 && n >= 0 => Ok(b), _ => Err(t.throw("Ljava/lang/ArrayIndexOutOfBoundsException;", "parcel")) }
}

pub static TABLE: Table = &[
    ("Landroid/os/Parcel;->nativeCreate()J", |_, _| { let mut x = Parcel::default(); x.work = NO_WORK; boxed(x) }),
    ("Landroid/os/Parcel;->nativeDestroy(J)V", |_, a| { drop_box::<Parcel>(a.j(0) as usize); Ok(0) }),
    ("Landroid/os/Parcel;->nativeFreeBuffer(J)J", |_, a| { let x = p(a, 0); x.clear_items(0); x.d = vec![]; x.pos = 0; Ok(0) }),
    ("Landroid/os/Parcel;->nativeDataSize(J)I", |_, a| Ok(p(a, 0).d.len() as u64)),
    ("Landroid/os/Parcel;->nativeDataAvail(J)I", |_, a| { let x = p(a, 0); Ok(x.d.len().saturating_sub(x.pos) as u64) }),
    ("Landroid/os/Parcel;->nativeDataPosition(J)I", |_, a| Ok(p(a, 0).pos as u64)),
    ("Landroid/os/Parcel;->nativeDataCapacity(J)I", |_, a| Ok(p(a, 0).d.capacity() as u64)),
    ("Landroid/os/Parcel;->nativeSetDataSize(JI)J", |_, a| { let x = p(a, 0); let n = a.i(2).max(0) as usize; x.clear_items(n); x.d.resize(n, 0); x.pos = x.pos.min(n); Ok(0) }),
    ("Landroid/os/Parcel;->nativeSetDataPosition(JI)V", |_, a| { p(a, 0).pos = a.i(2).max(0) as usize; Ok(0) }),
    ("Landroid/os/Parcel;->nativeSetDataCapacity(JI)V", |_, a| { let x = p(a, 0); let n = a.i(2).max(0) as usize; if n > x.d.len() { x.d.reserve(n - x.d.len()); } Ok(0) }),
    ("Landroid/os/Parcel;->nativePushAllowFds(JZ)Z", |_, a| { let x = p(a, 0); let was = !x.no_fds; if !a.b(2) { x.no_fds = true; } Ok(was as u64) }),
    ("Landroid/os/Parcel;->nativeRestoreAllowFds(JZ)V", |_, a| { p(a, 0).no_fds = !a.b(2); Ok(0) }),
    ("Landroid/os/Parcel;->nativeHasFileDescriptors(J)Z", |_, a| Ok(p(a, 0).items.iter().any(|i| matches!(i.1, Item::Fd(_))) as u64)),
    ("Landroid/os/Parcel;->nativeWriteInt(JI)V", |_, a| { p(a, 0).put_i(a.i(2)); Ok(0) }),
    ("Landroid/os/Parcel;->nativeWriteFloat(JF)V", |_, a| { p(a, 0).put_i(a.i(2)); Ok(0) }),
    ("Landroid/os/Parcel;->nativeWriteLong(JJ)V", |_, a| { p(a, 0).put(&a.j(2).to_le_bytes()); Ok(0) }),
    ("Landroid/os/Parcel;->nativeWriteDouble(JD)V", |_, a| { p(a, 0).put(&a.j(2).to_le_bytes()); Ok(0) }),
    ("Landroid/os/Parcel;->nativeReadInt(J)I", |_, a| Ok(p(a, 0).get_i() as u32 as u64)),
    ("Landroid/os/Parcel;->nativeReadFloat(J)F", |_, a| Ok(p(a, 0).get_i() as u32 as u64)),
    ("Landroid/os/Parcel;->nativeReadLong(J)J", |_, a| Ok(p(a, 0).get_j() as u64)),
    ("Landroid/os/Parcel;->nativeReadDouble(J)D", |_, a| Ok(p(a, 0).get_j() as u64)),
    ("Landroid/os/Parcel;->nativeWriteString16(JLjava/lang/String;)V", |_, a| { p(a, 0).put_str16((a.r(2) != 0).then(|| chars(a.r(2))).as_deref()); Ok(0) }),
    ("Landroid/os/Parcel;->nativeReadString16(J)Ljava/lang/String;", |t, a| Ok(match p(a, 0).get_str16() { Some(s) => t.string16(&s)?, None => 0 } as u64)),
    ("Landroid/os/Parcel;->nativeWriteString8(JLjava/lang/String;)V", |_, a| {
        let x = p(a, 0);
        if a.r(2) == 0 { x.put_i(-1); return Ok(0); }
        let mut b = text(a.r(2)).into_bytes();
        x.put_i(b.len() as i32);
        b.push(0);
        x.put(&b);
        Ok(0)
    }),
    ("Landroid/os/Parcel;->nativeReadString8(J)Ljava/lang/String;", |t, a| {
        let x = p(a, 0);
        let n = x.get_i();
        if n < 0 { return Ok(0); }
        let Some(b) = x.take(n as usize + 1) else { return Ok(0) };
        let s = String::from_utf8_lossy(&b[..n as usize]).into_owned();
        Ok(t.string(&s)? as u64)
    }),
    ("Landroid/os/Parcel;->nativeWriteByteArray(J[BII)V", |t, a| { let x = p(a, 0); if a.r(2) == 0 { x.put_i(-1); return Ok(0); } let b = slice(t, a.r(2), a.i(3), a.i(4))?; x.put_i(b.len() as i32); x.put(b); Ok(0) }),
    ("Landroid/os/Parcel;->nativeCreateByteArray(J)[B", |t, a| { let x = p(a, 0); let n = x.get_i(); if n < 0 { return Ok(0); } match x.take(n as usize) { Some(b) => Ok(t.new_bytes(b)? as u64), None => Ok(0) } }),
    ("Landroid/os/Parcel;->nativeReadByteArray(J[BI)Z", |_, a| {
        let x = p(a, 0);
        let n = x.get_i();
        if n < 0 || n != a.i(3) || a.r(2) == 0 || array_len(a.r(2)) < n as usize { return Ok(0); }
        match x.take(n as usize) { Some(b) => { array_mut::<u8>(a.r(2))[..n as usize].copy_from_slice(b); Ok(1) } None => Ok(0) }
    }),
    ("Landroid/os/Parcel;->nativeWriteBlob(J[BII)V", |t, a| { let x = p(a, 0); if a.r(2) == 0 { x.put_i(-1); return Ok(0); } let b = slice(t, a.r(2), a.i(3), a.i(4))?; x.put_i(b.len() as i32); x.put_i(0); x.put(b); Ok(0) }),
    ("Landroid/os/Parcel;->nativeReadBlob(J)[B", |t, a| { let x = p(a, 0); let n = x.get_i(); if n < 0 { return Ok(0); } x.get_i(); match x.take(n as usize) { Some(b) => Ok(t.new_bytes(b)? as u64), None => Ok(0) } }),
    ("Landroid/os/Parcel;->nativeGetBlobAshmemSize(J)J", |_, _| Ok(0)),
    ("Landroid/os/Parcel;->nativeWriteStrongBinder(JLandroid/os/IBinder;)V", |_, a| { p(a, 0).put_binder(a.r(2)); Ok(0) }),
    ("Landroid/os/Parcel;->nativeReadStrongBinder(J)Landroid/os/IBinder;", |_, a| Ok(p(a, 0).get_binder() as u64)),
    ("Landroid/os/Parcel;->nativeWriteFileDescriptor(JLjava/io/FileDescriptor;)J", |t, a| {
        let x = p(a, 0);
        if x.no_fds { return Err(t.throw("Ljava/lang/RuntimeException;", "Not allowed to write file descriptors here")); }
        let fd = io::fd_num(t, a.r(2))?;
        let Ok(fd) = posix::dup(fd) else { return Err(t.throw("Ljava/lang/IllegalArgumentException;", "Bad file descriptor")) };
        x.put_object(FD, fd as u64, Some(Item::Fd(fd)));
        Ok(0)
    }),
    ("Landroid/os/Parcel;->nativeReadFileDescriptor(J)Ljava/io/FileDescriptor;", |t, a| {
        let Some(Item::Fd(f)) = p(a, 0).get_object() else { return Ok(0) };
        let Ok(f) = posix::dup(*f) else { return Ok(0) };
        Ok(io::new_fd(t, f)? as u64)
    }),
    ("Landroid/os/Parcel;->nativeMarshall(J)[B", |t, a| { let x = p(a, 0); if !x.items.is_empty() { return Err(t.throw("Ljava/lang/RuntimeException;", "Tried to marshall a Parcel that contained Binder objects.")); } Ok(t.new_bytes(&x.d)? as u64) }),
    ("Landroid/os/Parcel;->nativeUnmarshall(J[BII)J", |t, a| { let b = slice(t, a.r(2), a.i(3), a.i(4))?; let x = p(a, 0); x.clear_items(0); x.d = b.to_vec(); x.pos = 0; Ok(0) }),
    ("Landroid/os/Parcel;->nativeCompareData(JJ)I", |_, a| Ok(p(a, 0).d.cmp(&p(a, 2).d) as i32 as u32 as u64)),
    ("Landroid/os/Parcel;->nativeAppendFrom(JJII)J", |t, a| {
        let (x, y) = (p(a, 0), p(a, 2));
        let (off, n) = (a.i(4).max(0) as usize, a.i(5).max(0) as usize);
        let Some(b) = y.d.get(off..off.wrapping_add(n)).map(|b| b.to_vec()) else { return Err(bad(t, "appendFrom")) };
        let at = x.pos;
        let add: Vec<_> = y.items.iter().filter(|i| i.0 >= off && i.0 + 24 <= off + n).filter_map(|(o, i)| Some((at + o - off, match i { Item::Binder(g) => Item::Binder(gc::global(gc::global_get(*g))), Item::Fd(f) => Item::Fd(posix::dup(*f).ok()?) }))).collect();
        x.put(&b);
        x.items.extend(add);
        Ok(0)
    }),
    ("Landroid/os/Parcel;->nativeWriteInterfaceToken(JLjava/lang/String;)V", |_, a| { let x = p(a, 0); x.put_i(0x42 << 24); x.put_i(NO_WORK); x.put_i(SYST); x.put_str16((a.r(2) != 0).then(|| chars(a.r(2))).as_deref()); Ok(0) }),
    ("Landroid/os/Parcel;->nativeEnforceInterface(JLjava/lang/String;)V", |t, a| {
        let x = p(a, 0);
        x.get_i();
        x.work = x.get_i();
        x.get_i();
        if x.get_str16() != (a.r(2) != 0).then(|| chars(a.r(2))) { return Err(t.throw("Ljava/lang/SecurityException;", "Binder invocation to an incorrect interface")); }
        Ok(0)
    }),
    ("Landroid/os/Parcel;->nativeReadCallingWorkSourceUid(J)I", |_, a| Ok(p(a, 0).work as u32 as u64)),
    ("Landroid/os/Parcel;->nativeReplaceCallingWorkSourceUid(JI)Z", |_, a| { p(a, 0).work = a.i(2); Ok(1) }),
    ("Landroid/os/Parcel;->getGlobalAllocSize()J", |_, _| Ok(0)),
    ("Landroid/os/Parcel;->getGlobalAllocCount()J", |_, _| Ok(0)),
    // ---- Binder: вызывающий всегда мы сами ----
    ("Landroid/os/Binder;->getCallingPid()I", |_, _| Ok(std::process::id() as u64)),
    ("Landroid/os/Binder;->getCallingUid()I", |_, _| Ok(vm::config().uid as u64)),
    ("Landroid/os/Binder;->isHandlingTransaction()Z", |_, _| Ok(0)),
    ("Landroid/os/Binder;->clearCallingIdentity()J", |_, _| Ok((vm::config().uid as u64) << 32 | std::process::id() as u64)),
    ("Landroid/os/Binder;->restoreCallingIdentity(J)V", |_, _| Ok(0)),
    ("Landroid/os/Binder;->setThreadStrictModePolicy(I)V", |_, a| { STRICT.set(a.i(0)); Ok(0) }),
    ("Landroid/os/Binder;->getThreadStrictModePolicy()I", |_, _| Ok(STRICT.get() as u32 as u64)),
    ("Landroid/os/Binder;->setCallingWorkSourceUid(I)J", |_, a| Ok(WORK.replace(a.i(0)) as u32 as u64)),
    ("Landroid/os/Binder;->getCallingWorkSourceUid()I", |_, _| Ok(WORK.get() as u32 as u64)),
    ("Landroid/os/Binder;->clearCallingWorkSource()J", |_, _| Ok(WORK.replace(NO_WORK) as u32 as u64)),
    ("Landroid/os/Binder;->restoreCallingWorkSource(J)V", |_, a| { WORK.set(a.i(0)); Ok(0) }),
    ("Landroid/os/Binder;->markVintfStability()V", |_, _| Ok(0)),
    ("Landroid/os/Binder;->flushPendingCommands()V", |_, _| Ok(0)),
    ("Landroid/os/Binder;->blockUntilThreadAvailable()V", |_, _| Ok(0)),
    ("Landroid/os/Binder;->getNativeBBinderHolder()J", |_, _| boxed(0u8)),
    ("Landroid/os/Binder;->getNativeFinalizer()J", |_, _| finalizer::<u8>()),
    ("Landroid/os/Binder;->getExtension()Landroid/os/IBinder;", |_, _| Ok(0)),
    ("Landroid/os/Binder;->setExtension(Landroid/os/IBinder;)V", |_, _| Ok(0)),
    ("Landroid/os/BinderProxy;->getNativeFinalizer()J", |_, _| finalizer::<u8>()),
    ("Lcom/android/internal/os/BinderInternal;->getContextObject()Landroid/os/IBinder;", |_, _| Ok(0)),
    ("Lcom/android/internal/os/BinderInternal;->joinThreadPool()V", |_, _| Ok(0)),
    ("Lcom/android/internal/os/BinderInternal;->disableBackgroundScheduling(Z)V", |_, _| Ok(0)),
    ("Lcom/android/internal/os/BinderInternal;->setMaxThreads(I)V", |_, _| Ok(0)),
    ("Lcom/android/internal/os/BinderInternal;->handleGc()V", |_, _| Ok(0)),
    ("Lcom/android/internal/os/BinderInternal;->nSetBinderProxyCountEnabled(Z)V", |_, _| Ok(0)),
    ("Lcom/android/internal/os/BinderInternal;->nSetBinderProxyCountWatermarks(II)V", |_, _| Ok(0)),
    ("Lcom/android/internal/os/BinderInternal;->nGetBinderProxyCount(I)I", |_, _| Ok(0)),
];
thread_local! { static STRICT: std::cell::Cell<i32> = const { std::cell::Cell::new(0) }; static WORK: std::cell::Cell<i32> = const { std::cell::Cell::new(NO_WORK) }; }
