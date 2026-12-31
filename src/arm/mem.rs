//! Память нативного кода: mmap, munmap, mprotect внутри одного большого куска адресов.
//! Адрес для приложения = адрес в нашем процессе. Незанятые страницы всегда нулевые и не занимают памяти.
use crate::{os, posix::{self, *}};
use std::{collections::{BTreeMap, HashSet}, sync::{Arc, Mutex, OnceLock}};

pub const PAGE: u64 = 4096;
/// Адресов хватает с запасом: malloc в bionic сразу бронирует больше 8 ГБ.
const SIZE: u64 = 64 << 30;

#[derive(Clone)]
struct Area { end: u64, prot: i32, used: bool, file: Option<(Arc<str>, u64)>, name: Arc<str> }
#[derive(Default)]
struct Map { areas: BTreeMap<u64, Area>, next: u64, shared: BTreeMap<u64, (u64, bool, Arc<str>, HashSet<u64>)> }
static MAP: Mutex<Option<Map>> = Mutex::new(None);

pub fn base() -> u64 { static B: OnceLock<u64> = OnceLock::new(); *B.get_or_init(|| (os::reserve_low(SIZE as usize + (1 << 21)) as u64).next_multiple_of(1 << 21)) }
pub fn inside(a: u64, n: u64) -> bool { a >= base() && a.checked_add(n).is_some_and(|e| e <= base() + SIZE) }
fn up(x: u64) -> u64 { x.div_ceil(PAGE) * PAGE }
fn with<T>(f: impl FnOnce(&mut Map) -> T) -> T { f(MAP.lock().unwrap().get_or_insert_with(|| Map { next: base(), ..Default::default() })) }

impl Map {
    /// Разрезать участок, накрывающий `a`, на два.
    fn split(&mut self, a: u64) {
        let Some((&s, x)) = self.areas.range(..a).next_back() else { return };
        if x.end <= a { return }
        let mut y = x.clone(); if let Some(f) = &mut y.file { f.1 += a - s; }
        self.areas.get_mut(&s).unwrap().end = a; self.areas.insert(a, y);
    }
    fn within(&mut self, a: u64, e: u64) -> Vec<u64> { self.split(a); self.split(e); self.areas.range(a..e).map(|x| *x.0).collect() }
    fn clear(&mut self, a: u64, e: u64) { for k in self.within(a, e) { let x = self.areas.remove(&k).unwrap(); if x.used { os::fresh(k as *mut u8, (x.end - k) as usize); } } }
    fn gap(&self, len: u64, align: u64) -> Option<u64> {
        for from in [self.next, base()] {
            let mut a = from.next_multiple_of(align);
            if let Some((_, x)) = self.areas.range(..=a).next_back() { if x.end > a { a = x.end.next_multiple_of(align) } }
            for (&s, x) in self.areas.range(a..) { if s >= a + len { break } a = x.end.max(a).next_multiple_of(align); }
            if inside(a, len) { return Some(a) }
        }
        None
    }
}

pub fn map(addr: u64, len: u64, prot: i32, flags: i32, fd: i32, off: u64) -> E<u64> {
    let len = up(len); if len == 0 || off % PAGE != 0 { return Err(EINVAL) }
    let (anon, shared, fixed) = (flags & 0x20 != 0, flags & 3 == 1, flags & 0x100010 != 0);
    let d = if anon { None } else { Some(posix::get(fd)?) };
    if let (Some(d), true, false) = (&d, shared, fixed) {
        // общая с файлом память — отображение системы (адрес может быть любым)
        if let Kind::Disk(f) = &d.kind { if off % 65536 == 0 {
            let size = f.metadata().map_or(0, |m| m.len()).saturating_sub(off); if size == 0 { return Err(EINVAL) }
            let p = os::share_file(f, off, len.min(size) as usize, prot & 2 != 0).map_err(|e| errno(&e))? as u64;
            with(|m| m.shared.insert(p, (len.min(size), prot & 2 != 0, d.path.as_str().into(), HashSet::new()))); return Ok(p);
        } }
    }
    let a = with(|m| -> E<u64> {
        let a = if fixed { if addr % PAGE != 0 || !inside(addr, len) { return Err(ENOMEM) } if flags & 0x100000 != 0 && !m.within(addr, addr + len).is_empty() { return Err(EEXIST) } m.clear(addr, addr + len); addr }
            else { let a = m.gap(len, if len >= 1 << 21 { 1 << 16 } else { PAGE }).ok_or(ENOMEM)?; m.next = a + len; a };
        if prot != 0 && !os::commit(a as *mut u8, len as usize) { return Err(ENOMEM) }
        m.areas.insert(a, Area { end: a + len, prot, used: prot != 0 || d.is_some(), file: d.as_ref().map(|d| (posix::normal(&d.path).into(), off)), name: "".into() });
        Ok(a)
    })?;
    if d.is_some() {
        if prot == 0 { os::commit(a as *mut u8, len as usize); }
        let b = unsafe { std::slice::from_raw_parts_mut(a as *mut u8, len as usize) }; let mut at = 0;
        while at < b.len() { match posix::pread(fd, &mut b[at..], off as i64 + at as i64) { Ok(0) => break, Ok(n) => at += n, Err(e) => { unmap(a, len)?; return Err(e) } } }
    }
    super::code_changed(a, len);
    Ok(a)
}
pub fn unmap(a: u64, len: u64) -> E<()> {
    if a % PAGE != 0 || len == 0 { return Err(EINVAL) }
    // общее отображение Windows снимает только целиком: ждём, пока приложение отпустит все его страницы
    if !inside(a, len) { with(|m| {
        let Some((&s, x)) = m.shared.range_mut(..=a).next_back() else { return }; let size = up(x.0); if a >= s + size { return }
        for p in (a - s) / PAGE..((a - s + up(len)).min(size)) / PAGE { x.3.insert(p); }
        if x.3.len() as u64 == size / PAGE { let n = x.0; m.shared.remove(&s); os::unshare(s as *mut u8, n as usize); }
    }); return Ok(()) }
    super::code_changed(a, len);
    with(|m| m.clear(a, a + up(len))); Ok(())
}
pub fn protect(a: u64, len: u64, prot: i32) -> E<()> {
    let len = up(len); if a % PAGE != 0 { return Err(EINVAL) } if len == 0 || !inside(a, len) { return Ok(()) }
    with(|m| {
        let v = m.within(a, a + len); if v.is_empty() { return Err(ENOMEM) }
        for k in v { let x = m.areas.get_mut(&k).unwrap(); if prot != 0 && x.prot == 0 && !os::commit(k as *mut u8, (x.end - k) as usize) { return Err(ENOMEM) } x.prot = prot; x.used |= prot != 0; }
        Ok(())
    })
}
/// MADV_DONTNEED и подобное: содержимое забыто.
pub fn forget(a: u64, len: u64) {
    if !inside(a, len) { return }
    with(|m| for k in m.within(a, a + up(len)) { let x = &m.areas[&k]; if x.used && x.file.is_none() { let n = (x.end - k) as usize; os::fresh(k as *mut u8, n); os::commit(k as *mut u8, n); } })
}
pub fn remap(a: u64, old: u64, new: u64, flags: i32) -> E<u64> {
    let (old, new) = (up(old), up(new));
    if new <= old { if new < old { unmap(a + new, old - new)?; } return Ok(a) }
    let prot = with(|m| m.areas.range(..=a).next_back().map_or(3, |x| x.1.prot));
    if inside(a, new) && with(|m| m.areas.range(a + old..a + new).next().is_none()) { map(a + old, new - old, prot, 0x32, -1, 0)?; return Ok(a) }
    if flags & 1 == 0 { return Err(ENOMEM) }
    let n = map(0, new, prot, 0x22, -1, 0)?;
    unsafe { std::ptr::copy_nonoverlapping(a as *const u8, n as *mut u8, old as usize) };
    unmap(a, old)?; Ok(n)
}
/// Имя участка (prctl PR_SET_VMA): видно в /proc/self/maps.
pub fn name(a: u64, len: u64, s: &str) { if inside(a, len) { with(|m| for k in m.within(a, a + up(len)) { m.areas.get_mut(&k).unwrap().name = s.into(); }) } }
pub fn readable(a: u64) -> bool { with(|m| m.areas.range(..=a).next_back().is_some_and(|x| x.1.end > a && x.1.prot & 1 != 0)) }
pub fn synced(a: u64, len: u64) { if with(|m| m.shared.contains_key(&a)) { os::sync(a as *mut u8, len as usize); } }

pub fn maps() -> String {
    let mut s = String::new();
    with(|m| {
        for (a, x) in &m.areas {
            let p = |b: i32, c: char| if x.prot & b != 0 { c } else { '-' };
            let (f, o) = x.file.as_ref().map_or((x.name.to_string(), 0), |f| (f.0.to_string(), f.1));
            s += &format!("{a:x}-{:x} {}{}{}p {o:08x} {} {:<8}{}{f}\n", x.end, p(1, 'r'), p(2, 'w'), p(4, 'x'), if x.file.is_some() { "fd:05" } else { "00:00" }, if x.file.is_some() { 1000 + o % 97 } else { 0 }, if f.is_empty() { "" } else { "                   " });
        }
        for (a, (n, w, f, _)) in &m.shared { s += &format!("{a:x}-{:x} r{}-s 00000000 fd:05 1                       {f}\n", a + up(*n), if *w { 'w' } else { '-' }); }
    });
    s
}
